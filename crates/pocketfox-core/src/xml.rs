use quick_xml::{Reader, Writer, events::Event};
use std::io::Write;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XmlFormat {
    Pretty,
    Compact,
}

enum XmlNode {
    Element {
        start: quick_xml::events::BytesStart<'static>,
        children: Vec<XmlNode>,
        end: quick_xml::events::BytesEnd<'static>,
    },
    Event(Event<'static>),
}

struct ElementFrame {
    start: quick_xml::events::BytesStart<'static>,
    children: Vec<XmlNode>,
}

pub fn format_xml(input: &str, format: XmlFormat) -> Result<String, String> {
    roxmltree::Document::parse(input).map_err(|error| error.to_string())?;

    let mut reader = Reader::from_str(input);
    reader.config_mut().trim_text(false);
    let mut roots = Vec::new();
    let mut stack: Vec<ElementFrame> = Vec::new();
    loop {
        let event = reader
            .read_event()
            .map_err(|error| error.to_string())?
            .into_owned();
        match event {
            Event::Start(start) => stack.push(ElementFrame {
                start,
                children: Vec::new(),
            }),
            Event::End(end) => {
                let frame = stack
                    .pop()
                    .ok_or_else(|| "unexpected closing XML element".to_owned())?;
                push_node(
                    &mut roots,
                    &mut stack,
                    XmlNode::Element {
                        start: frame.start,
                        children: frame.children,
                        end,
                    },
                );
            }
            Event::Eof => break,
            event => push_node(&mut roots, &mut stack, XmlNode::Event(event)),
        }
    }

    let mut output = Vec::new();
    {
        let mut writer = Writer::new(&mut output);
        let mut wrote_root = false;
        for node in roots.iter().filter(|node| !is_ignorable_text(node)) {
            if format == XmlFormat::Pretty && wrote_root {
                writer
                    .get_mut()
                    .write_all(b"\n")
                    .map_err(|error| error.to_string())?;
            }
            write_node(&mut writer, node, 0, format)?;
            wrote_root = true;
        }
    }
    String::from_utf8(output).map_err(|error| error.to_string())
}

fn push_node(roots: &mut Vec<XmlNode>, stack: &mut [ElementFrame], node: XmlNode) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(node);
    } else {
        roots.push(node);
    }
}

fn write_node<W: Write>(
    writer: &mut Writer<W>,
    node: &XmlNode,
    depth: usize,
    format: XmlFormat,
) -> Result<(), String> {
    match node {
        XmlNode::Event(Event::Empty(start)) => {
            let content = std::str::from_utf8(start.as_ref())
                .map_err(|error| error.to_string())?
                .trim_end()
                .to_owned();
            let normalized =
                quick_xml::events::BytesStart::from_content(content, start.name().as_ref().len());
            writer
                .write_event(Event::Empty(normalized))
                .map_err(|error| error.to_string())
        }
        XmlNode::Event(event) => writer
            .write_event(event.borrow())
            .map_err(|error| error.to_string()),
        XmlNode::Element {
            start,
            children,
            end,
        } => {
            writer
                .write_event(Event::Start(start.borrow()))
                .map_err(|error| error.to_string())?;
            let structural = children.iter().any(is_element) && !has_significant_text(children);
            for child in children {
                if structural && is_ignorable_text(child) {
                    continue;
                }
                if structural && format == XmlFormat::Pretty {
                    write_indent(writer, depth + 1)?;
                }
                write_node(writer, child, depth + 1, format)?;
            }
            if structural && format == XmlFormat::Pretty {
                write_indent(writer, depth)?;
            }
            writer
                .write_event(Event::End(end.borrow()))
                .map_err(|error| error.to_string())
        }
    }
}

fn write_indent<W: Write>(writer: &mut Writer<W>, depth: usize) -> Result<(), String> {
    writer
        .get_mut()
        .write_all(format!("\n{}", "  ".repeat(depth)).as_bytes())
        .map_err(|error| error.to_string())
}

fn is_element(node: &XmlNode) -> bool {
    matches!(
        node,
        XmlNode::Element { .. } | XmlNode::Event(Event::Empty(_))
    )
}

fn is_ignorable_text(node: &XmlNode) -> bool {
    matches!(node, XmlNode::Event(Event::Text(text)) if text.as_ref().iter().all(u8::is_ascii_whitespace))
}

fn has_significant_text(nodes: &[XmlNode]) -> bool {
    nodes.iter().any(|node| match node {
        XmlNode::Event(Event::Text(text)) => !text.as_ref().iter().all(u8::is_ascii_whitespace),
        XmlNode::Event(Event::CData(_)) | XmlNode::Event(Event::GeneralRef(_)) => true,
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::{XmlFormat, format_xml};

    #[test]
    fn pretty_formats_element_only_content_without_changing_source() {
        let input = r#"<root><item id="1">one</item><item id="2">two</item></root>"#;
        assert_eq!(
            format_xml(input, XmlFormat::Pretty).unwrap(),
            "<root>\n  <item id=\"1\">one</item>\n  <item id=\"2\">two</item>\n</root>"
        );
        assert_eq!(
            input,
            r#"<root><item id="1">one</item><item id="2">two</item></root>"#
        );
    }

    #[test]
    fn compact_removes_only_element_separator_whitespace() {
        let input = "<root>\n  <item />\n  <item />\n</root>";
        assert_eq!(
            format_xml(input, XmlFormat::Compact).unwrap(),
            "<root><item/><item/></root>"
        );
    }

    #[test]
    fn mixed_content_keeps_text_and_namespace_names() {
        let input = r#"<p:root xmlns:p="urn:test">Hello <p:em>world</p:em> !</p:root>"#;
        assert_eq!(format_xml(input, XmlFormat::Pretty).unwrap(), input);
        assert_eq!(format_xml(input, XmlFormat::Compact).unwrap(), input);
    }

    #[test]
    fn invalid_xml_cannot_be_formatted() {
        assert!(format_xml("<root>", XmlFormat::Pretty).is_err());
    }
}
