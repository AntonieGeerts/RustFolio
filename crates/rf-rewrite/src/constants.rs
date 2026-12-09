//! Rewrite endpoint masks (`EP_*` constants from wp-includes/rewrite.php).

/// `EP_NONE`.
pub const EP_NONE: i64 = 0;
/// `EP_PERMALINK`.
pub const EP_PERMALINK: i64 = 1;
/// `EP_ATTACHMENT`.
pub const EP_ATTACHMENT: i64 = 2;
/// `EP_DATE`.
pub const EP_DATE: i64 = 4;
/// `EP_YEAR`.
pub const EP_YEAR: i64 = 8;
/// `EP_MONTH`.
pub const EP_MONTH: i64 = 16;
/// `EP_DAY`.
pub const EP_DAY: i64 = 32;
/// `EP_ROOT`.
pub const EP_ROOT: i64 = 64;
/// `EP_COMMENTS`.
pub const EP_COMMENTS: i64 = 128;
/// `EP_SEARCH`.
pub const EP_SEARCH: i64 = 256;
/// `EP_CATEGORIES`.
pub const EP_CATEGORIES: i64 = 512;
/// `EP_TAGS`.
pub const EP_TAGS: i64 = 1024;
/// `EP_AUTHORS`.
pub const EP_AUTHORS: i64 = 2048;
/// `EP_PAGES`.
pub const EP_PAGES: i64 = 4096;
/// `EP_ALL_ARCHIVES`.
pub const EP_ALL_ARCHIVES: i64 = EP_DATE | EP_YEAR | EP_MONTH | EP_DAY | EP_CATEGORIES | EP_TAGS | EP_AUTHORS;
/// `EP_ALL`.
pub const EP_ALL: i64 = EP_PERMALINK | EP_ATTACHMENT | EP_ROOT | EP_COMMENTS | EP_SEARCH | EP_PAGES | EP_ALL_ARCHIVES;
