//! 统一 24×24 网格与 1.65px 圆角描边风格的矢量图标（含 OCR 识别框图标）。
use super::{Icon, IconShape};

pub fn definitions() -> Vec<Icon> {
    vec![
        Icon::new(
            "grip",
            &[
                IconShape::Circle(9.5, 6.5, 1.15, 0.0),
                IconShape::Circle(14.5, 6.5, 1.15, 0.0),
                IconShape::Circle(9.5, 12.0, 1.15, 0.0),
                IconShape::Circle(14.5, 12.0, 1.15, 0.0),
                IconShape::Circle(9.5, 17.5, 1.15, 0.0),
                IconShape::Circle(14.5, 17.5, 1.15, 0.0),
            ],
        ),
        Icon::new(
            "shape-rectangle",
            &[IconShape::Rect(3.75, 5.75, 16.5, 12.5, 2.5, 1.65)],
        ),
        Icon::new("shape-circle", &[IconShape::Circle(12.0, 12.0, 7.6, 1.65)]),
        Icon::new(
            "shape-square",
            &[IconShape::Rect(4.5, 4.5, 15.0, 15.0, 2.5, 1.65)],
        ),
        Icon::new("shape-line", &[IconShape::Path("M5.5 18.5 18.5 5.5", 1.75)]),
        Icon::new(
            "shape-arrow",
            &[IconShape::Path("M5.5 18.5 18.5 5.5M11 5.5h7.5V13", 1.75)],
        ),
        Icon::new(
            "pen",
            &[
                IconShape::Path(
                    "M4.5 19.5 5.9 14.7 15.6 5a2.15 2.15 0 0 1 3.05 3.05L9 17.75 4.5 19.5Z",
                    1.65,
                ),
                IconShape::Path("M13.8 6.8 17.2 10.2", 1.65),
            ],
        ),
        Icon::new(
            "mark",
            &[IconShape::Path("M5.5 6.5h13M12 6.5v12M9.2 18.5h5.6", 1.75)],
        ),
        Icon::new(
            "number",
            &[
                IconShape::Circle(12.0, 12.0, 7.8, 1.65),
                IconShape::Path("M10.6 9.6 12.3 8.2v7.6M10.4 15.8h3.6", 1.65),
            ],
        ),
        Icon::new(
            "effects",
            &[
                IconShape::Rect(4.0, 4.0, 16.0, 16.0, 3.0, 1.6),
                IconShape::Rect(6.2, 6.2, 4.8, 4.8, 1.0, 0.0),
                IconShape::Rect(13.0, 6.2, 4.8, 4.8, 1.0, 1.25),
                IconShape::Rect(6.2, 13.0, 4.8, 4.8, 1.0, 1.25),
                IconShape::Rect(13.0, 13.0, 4.8, 4.8, 1.0, 0.0),
            ],
        ),
        Icon::new(
            "blur",
            &[
                IconShape::Path(
                    "M12 3.8C12 3.8 18 10.4 18 14.2a6 6 0 1 1-12 0C6 10.4 12 3.8 12 3.8Z",
                    1.65,
                ),
                IconShape::Path("M9.4 14.3a2.7 2.7 0 0 0 2.6 2.7", 1.45),
            ],
        ),
        Icon::new(
            "eraser",
            &[
                IconShape::Path(
                    "M5.2 14.3 13.4 6.1a2.1 2.1 0 0 1 3 0l2.4 2.4a2.1 2.1 0 0 1 0 3l-7.7 7.7H7.4l-2.2-2.2a2.1 2.1 0 0 1 0-2.7Z",
                    1.65,
                ),
                IconShape::Path("M9.8 9.7 14.3 14.2M6 19.2h13.2", 1.65),
            ],
        ),
        Icon::new(
            "highlight",
            &[
                IconShape::Path(
                    "M10.8 14.8 18.2 7.4a2.1 2.1 0 0 0 0-3l-1.1-1.1a2.1 2.1 0 0 0-3 0L6.7 10.7a1.4 1.4 0 0 0 0 2l2.1 2.1a1.4 1.4 0 0 0 2 0Z",
                    1.6,
                ),
                IconShape::Path("M7.3 12.1 5.2 15.8l3.9-.2 1.2-1.2", 1.55),
                IconShape::Rect(4.0, 18.2, 16.0, 2.3, 1.15, 0.0),
            ],
        ),
        Icon::new(
            "undo",
            &[IconShape::Path(
                "M8.5 5.5 4.5 9.5l4 4M4.5 9.5h9a5 5 0 0 1 0 10H11",
                1.65,
            )],
        ),
        Icon::new(
            "redo",
            &[IconShape::Path(
                "M15.5 5.5 19.5 9.5l-4 4M19.5 9.5h-9a5 5 0 0 0 0 10H13",
                1.65,
            )],
        ),
        Icon::new(
            "ocr",
            &[
                IconShape::Path(
                    "M4.5 8.5V6.2a1.7 1.7 0 0 1 1.7-1.7h2.3M15.5 4.5h2.3a1.7 1.7 0 0 1 1.7 1.7v2.3M19.5 15.5v2.3a1.7 1.7 0 0 1-1.7 1.7h-2.3M8.5 19.5H6.2a1.7 1.7 0 0 1-1.7-1.7v-2.3",
                    1.65,
                ),
                IconShape::Path("M8 9.2h8M8 12.2h8M8 15.2h5", 1.65),
            ],
        ),
        Icon::new(
            "longshot",
            &[
                IconShape::Rect(5.25, 3.75, 13.5, 16.5, 2.8, 1.65),
                IconShape::Path("M12 7.5v9M9.2 13.8 12 16.6l2.8-2.8", 1.65),
            ],
        ),
        Icon::new(
            "longshot-stop",
            &[IconShape::Rect(6.5, 6.5, 11.0, 11.0, 2.5, 0.0)],
        ),
        Icon::new(
            "pin",
            &[IconShape::Path(
                "M14.5 4.2 19.8 9.5M15.4 5.1l-4.2 4.2-3.5.7-1.5 1.5 5.3 5.3 1.5-1.5.7-3.5 4.2-4.2M9.5 14.5 4.5 19.5",
                1.65,
            )],
        ),
        Icon::new(
            "save",
            &[IconShape::Path(
                "M12 4.2v10.3M8.5 11.2 12 14.7l3.5-3.5M5 14.5v3a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-3",
                1.65,
            )],
        ),
        Icon::new(
            "copy",
            &[
                IconShape::Rect(8.5, 8.2, 10.5, 11.5, 2.2, 1.65),
                IconShape::Path(
                    "M6.5 15.8H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h7.5a2 2 0 0 1 2 2v.5",
                    1.65,
                ),
            ],
        ),
        Icon::new(
            "cancle",
            &[IconShape::Path("M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5", 1.8)],
        ),
        Icon::new(
            "chevron",
            &[IconShape::Path("m7.5 10 4.5 4.5 4.5-4.5", 1.8)],
        ),
    ]
}
