//! Weighted language markers for targets that support several languages.
pub(super) const MARKERS: &[(&str, &[(&str, usize)])] = &[
    (
        "rust",
        &[
            ("\\bfn\\s+[a-z_]\\w*\\s*[(<]", 4),
            ("\\bimpl\\b", 3),
            (
                "\\bpub(?:\\([^)]*\\))?\\s+(?:struct|enum|fn|trait|mod|use)\\b",
                4,
            ),
            ("\\blet\\s+mut\\b", 4),
            ("&self\\b", 4),
            ("\\buse\\s+[a-z_]\\w*::", 2),
        ],
    ),
    (
        "kotlin",
        &[
            ("\\bfun\\s+[A-Za-z_]\\w*\\s*\\(", 4),
            ("\\bval\\s+\\w+\\s*:", 2),
            ("\\bdata class\\b", 5),
            ("\\bcompanion object\\b", 4),
            ("@Composable\\b", 4),
            ("\\bimport\\s+[a-z][\\w.]*\\.", 2),
            ("\\?\\.", 1),
        ],
    ),
    (
        "swift",
        &[
            ("\\bfunc\\s+\\w+\\s*\\(", 4),
            (
                "\\b(?:public |package |private |internal |fileprivate |open |final )*(?:struct|class|protocol|actor|enum)\\s+[A-Z]",
                3,
            ),
            ("\\b(?:let|var)\\s+\\w+\\s*:", 1),
            ("\\bimport\\s+(?:Foundation|SwiftUI|UIKit|Combine)\\b", 5),
            ("\\bguard\\s+let\\b", 3),
            ("\\bif\\s+let\\b", 2),
            ("\\bself\\.", 1),
        ],
    ),
    (
        "typescript",
        &[
            ("\\binterface\\s+[A-Z]", 4),
            ("\\bfrom\\s+['\\\"]", 3),
            (
                "\\bexport\\s+(?:const|function|type|interface|class|default)\\b",
                3,
            ),
            ("=>", 1),
            ("\\bconst\\s+\\w+\\s*:", 1),
            ("\\bJSX\\.Element\\b", 4),
            ("\\bReact\\.", 2),
        ],
    ),
    (
        "python",
        &[
            ("^\\s*def\\s+\\w+\\s*\\(", 4),
            ("^\\s*class\\s+[A-Z]", 3),
            ("^\\s*from\\s+[\\w.]+\\s+import\\b", 3),
            ("\\bself\\b", 2),
            ("->\\s*[A-Za-z_]", 1),
        ],
    ),
    (
        "c",
        &[
            ("#include\\s*[<\\\"]", 5),
            ("\\btypedef\\b", 3),
            ("\\bstatic\\s+(?:inline\\s+)?\\w+", 1),
            ("\\bstruct\\s+\\w+\\s*\\{", 1),
            ("\\bvoid\\s+\\w+\\s*\\(", 2),
        ],
    ),
    (
        "cpp",
        &[
            ("\\bnamespace\\s+\\w+", 4),
            ("\\bstd::\\w+", 4),
            ("\\btemplate\\s*<", 4),
            ("\\bco_await\\b|\\bco_return\\b", 4),
            ("\\bconstexpr\\b|\\bnoexcept\\b", 3),
            ("#pragma\\s+once\\b", 4),
            ("\\bclass\\s+[A-Z]\\w*", 2),
        ],
    ),
    (
        "goose",
        &[
            ("\\bextern\\s+fn\\b", 5),
            ("\\bu8\\[>\\.\\.\\]|\\[\\.\\.\\d+\\]|\\[:\\]", 5),
            ("\\breturn\\s+from\\b", 5),
            ("\\bfn\\s+[a-z_]\\w*\\s*\\(", 3),
            ("\\b(?:struct|enum)\\s+[A-Z]\\w*\\s*\\{", 2),
        ],
    ),
];
