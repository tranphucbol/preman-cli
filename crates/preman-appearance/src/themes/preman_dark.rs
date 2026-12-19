//! preman's own dark theme, by hand like `themes/preman-dark.ts`; the other 42 are generated.

use std::borrow::Cow::Borrowed as B;

use crate::theme::{Theme, Variant};

pub static PREMAN_DARK: Theme = Theme {
    id: B("preman-dark"),
    name: B("preman Dark"),
    variant: Variant::Dark,
    source: B("preman"),
    licence: B("MIT"),
    colors: [
        B("#0e1016"), // canvas
        B("#141721"), // panel
        B("#1a1e2a"), // control
        B("#212635"), // hover
        B("#1b2741"), // selected
        B("#252a37"), // line
        B("#333a4b"), // line-strong
        B("#e2e6f0"), // ink
        B("#adb4c4"), // ink-dim
        B("#8a91a3"), // ink-faint
        B("#737b90"), // glyph
        B("#7c9cff"), // accent
        B("#6fd49b"), // ok
        B("#f0c674"), // warn
        B("#ff8080"), // danger
        B("#6fd49b"), // method-get
        B("#f0c674"), // method-post
        B("#7cb7ff"), // method-put
        B("#c3a0ff"), // method-patch
        B("#ff8080"), // method-delete
        B("#5ccfe0"), // method-grpc
    ],
    verbs: [
        B("#f2a56b"), // method-kafka
        B("#b8d86b"), // method-sql
    ],
    brands: [
        B("#4479a1"), // brand-mysql
        B("#5a7c89"), // brand-mariadb
        B("#dc1f16"), // brand-tidb
        B("#4169e1"), // brand-postgres
        B("#4f778d"), // brand-sqlite
    ],
    syntax: [
        B("#8a91a3"), // comment
        B("#9aa1b2"), // comment-doc
        B("#c3a0ff"), // keyword
        B("#ff8080"), // keyword-import
        B("#5ccfe0"), // storage-modifier
        B("#f0c674"), // atom
        B("#f0c674"), // number
        B("#6fd49b"), // string
        B("#5ccfe0"), // string-escape
        B("#8fe0b3"), // regex
        B("#ffa0a0"), // operator
        B("#8a91a3"), // punctuation
        B("#adb4c4"), // bracket
        B("#e2e6f0"), // variable
        B("#d6c2ff"), // parameter
        B("#7c9cff"), // property
        B("#5ccfe0"), // constant
        B("#7cb7ff"), // function
        B("#6fd49b"), // method
        B("#f0c674"), // type
        B("#f0c674"), // class-name
        B("#5ccfe0"), // namespace
        B("#c3a0ff"), // decorator
        B("#ff8080"), // label
        B("#5ccfe0"), // macro
        B("#ff8080"), // tag-name
        B("#f0c674"), // attribute-name
        B("#6fd49b"), // attribute-value
        B("#5ccfe0"), // url
        B("#ff8080"), // invalid
        B("#6fd49b"), // diff-added
        B("#f0c674"), // diff-modified
        B("#ff8080"), // diff-removed
        B("#7c9cff"), // heading
        B("#5ccfe0"), // link
        B("#ff92d0"), // template
    ],
    shadow_float: B("0 4px 12px rgb(6 8 14 / 0.55)"),
    flow: [
        B("#0a0c10"),                  // flow-ground
        B("#222632"),                  // flow-dot
        B("#f0a35c"),                  // flow-data
        B("#636875"),                  // flow-handle
        B("#171a25"),                  // node
        B("#21242f"),                  // node-head
        B("#282c36"),                  // node-head-hover
        B("#10121a"),                  // node-well
        B("#2c3241"),                  // node-border
        B("rgb(255 255 255 / 0.035)"), // node-halo
        B("#4e5463"),                  // wire
    ],
    shadow_node: B("0 1px 2px rgb(0 0 0 / 0.55), 0 8px 24px rgb(0 0 0 / 0.38)"),
    shadow_node_lift: B("0 2px 4px rgb(0 0 0 / 0.55), 0 16px 40px rgb(0 0 0 / 0.50)"),
};
