use std::{env, fs, path::PathBuf, process::Command};

fn word(out: &mut Vec<u8>, value: u16) {
    out.extend(value.to_le_bytes());
}

fn dword(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}

fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    dword(out, data.len() as u32);
    dword(out, 32);
    word(out, 0xffff);
    word(out, kind);
    word(out, 0xffff);
    word(out, id);
    dword(out, 0);
    word(out, 0x1030);
    word(out, 0x0409);
    dword(out, 0);
    dword(out, 0);
    out.extend(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn main() {
    let icon_path = "assets/pocketfox.ico";
    println!("cargo:rerun-if-changed={icon_path}");
    println!("cargo:rerun-if-env-changed=WINDRES");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let icon = fs::read(icon_path).expect("read Windows icon");
    let count = u16::from_le_bytes([icon[4], icon[5]]);
    let mut res = Vec::new();
    // The mandatory empty resource precedes the icon and icon-group resources.
    dword(&mut res, 0);
    dword(&mut res, 32);
    word(&mut res, 0xffff);
    word(&mut res, 0);
    word(&mut res, 0xffff);
    word(&mut res, 0);
    res.extend([0; 16]);
    let mut group = vec![0, 0, 1, 0];
    word(&mut group, count);
    for index in 0..count {
        let entry = 6 + usize::from(index) * 16;
        let size = u32::from_le_bytes(icon[entry + 8..entry + 12].try_into().unwrap());
        let offset = u32::from_le_bytes(icon[entry + 12..entry + 16].try_into().unwrap());
        let id = index + 1;
        resource(
            &mut res,
            3,
            id,
            &icon[offset as usize..(offset + size) as usize],
        );
        group.extend(&icon[entry..entry + 12]);
        word(&mut group, id);
    }
    resource(&mut res, 14, 1, &group);
    let path = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("pocketfox-icon.res");
    fs::write(&path, res).expect("write Windows icon resources");
    let link_path = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let object = path.with_extension("o");
        let windres = env::var_os("WINDRES").unwrap_or_else(|| "windres".into());
        let status = Command::new(windres)
            .args(["-J", "res", "-O", "coff", "-i"])
            .arg(&path)
            .arg("-o")
            .arg(&object)
            .status()
            .expect("run windres for Windows icon");
        assert!(status.success(), "windres failed");
        object
    } else {
        path
    };
    println!("cargo:rustc-link-arg={}", link_path.display());
}
