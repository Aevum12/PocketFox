pub(super) use pocketfox_core::{
    ResponseSearchOptions as SearchOptions, ResponseSearchResult as SearchResult,
    search_response_body as search_body, search_response_text as search_text,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SearchTarget {
    Body,
    Headers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QueryMode {
    Text,
    JsonPath,
    XPath,
}
