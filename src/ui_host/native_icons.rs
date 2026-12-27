//! 统一 24×24 网格与 1.85px 圆角几何描边风格的矢量图标。
use super::{Icon, IconShape};

pub fn definitions() -> Vec<Icon> {
    vec![
        Icon::new("check", &[IconShape::Path("M5 12 9.5 16.5 19 6.5", 2.8)]),
        Icon::new(
            "pipette",
            &[IconShape::Path(
                "M14 6 17.5 2.5a2.8 2.8 0 0 1 4 4L18 10M11 4l9 9M12.5 5.5 3 15v3l-1 3 3-1h3l9.5-9.5M7 15l6-6",
                1.8,
            )],
        ),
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
            &[IconShape::Rect(3.5, 5.5, 17.0, 13.0, 2.2, 1.85)],
        ),
        Icon::new("shape-circle", &[IconShape::Circle(12.0, 12.0, 7.6, 1.85)]),
        Icon::new(
            "shape-square",
            &[IconShape::Rect(4.5, 4.5, 15.0, 15.0, 2.2, 1.85)],
        ),
        Icon::new("shape-line", &[IconShape::Path("M5.5 18.5 18.5 5.5", 1.9)]),
        Icon::new(
            "shape-arrow",
            &[IconShape::Path("M6 18 18 6M10.5 6H18v7.5", 1.9)],
        ),
        Icon::new(
            "pen",
            &[
                IconShape::Path(
                    "M4.5 19.5 6 14.4 15.6 4.8a2.1 2.1 0 0 1 3 3L9 17.4 4.5 19.5Z",
                    1.85,
                ),
                IconShape::Path("M13.6 6.8 17.2 10.4", 1.8),
            ],
        ),
        Icon::new(
            "mark",
            &[IconShape::Path(
                "M5.5 6.2h13M12 6.2v12.2M9.2 18.4h5.6",
                2.05,
            )],
        ),
        Icon::new(
            "number",
            &[
                IconShape::Circle(12.0, 12.0, 7.8, 1.8),
                IconShape::Path("M10.6 9.6 12.3 8.2v7.6M10.4 15.8h3.6", 1.75),
            ],
        ),
        Icon::new(
            "effects",
            &[
                // 圆形网点矩阵（参考设计图第 6 个图标）：5×5 去掉四角，由中心向外渐小。
                IconShape::Circle(8.6, 5.2, 0.85, 0.0),
                IconShape::Circle(12.0, 5.2, 0.9, 0.0),
                IconShape::Circle(15.4, 5.2, 0.85, 0.0),
                IconShape::Circle(5.2, 8.6, 0.85, 0.0),
                IconShape::Circle(8.6, 8.6, 1.05, 0.0),
                IconShape::Circle(12.0, 8.6, 1.15, 0.0),
                IconShape::Circle(15.4, 8.6, 1.05, 0.0),
                IconShape::Circle(18.8, 8.6, 0.85, 0.0),
                IconShape::Circle(5.2, 12.0, 0.9, 0.0),
                IconShape::Circle(8.6, 12.0, 1.15, 0.0),
                IconShape::Circle(12.0, 12.0, 1.25, 0.0),
                IconShape::Circle(15.4, 12.0, 1.15, 0.0),
                IconShape::Circle(18.8, 12.0, 0.9, 0.0),
                IconShape::Circle(5.2, 15.4, 0.85, 0.0),
                IconShape::Circle(8.6, 15.4, 1.05, 0.0),
                IconShape::Circle(12.0, 15.4, 1.15, 0.0),
                IconShape::Circle(15.4, 15.4, 1.05, 0.0),
                IconShape::Circle(18.8, 15.4, 0.85, 0.0),
                IconShape::Circle(8.6, 18.8, 0.85, 0.0),
                IconShape::Circle(12.0, 18.8, 0.9, 0.0),
                IconShape::Circle(15.4, 18.8, 0.85, 0.0),
            ],
        ),
        Icon::new(
            "blur",
            &[
                IconShape::Path(
                    "M12 3.8C12 3.8 18 10.4 18 14.2a6 6 0 1 1-12 0C6 10.4 12 3.8 12 3.8Z",
                    1.8,
                ),
                IconShape::Path("M9.4 14.3a2.7 2.7 0 0 0 2.6 2.7", 1.55),
            ],
        ),
        Icon::new(
            "eraser",
            &[
                IconShape::Path(
                    "M5.2 14.3 13.4 6.1a2.1 2.1 0 0 1 3 0l2.4 2.4a2.1 2.1 0 0 1 0 3l-7.7 7.7H7.4l-2.2-2.2a2.1 2.1 0 0 1 0-2.7Z",
                    1.8,
                ),
                IconShape::Path("M9.8 9.7 14.3 14.2M6 19.2h13.2", 1.8),
            ],
        ),
        Icon::new(
            "highlight",
            &[
                IconShape::Path(
                    "M10.8 14.8 18.2 7.4a2.1 2.1 0 0 0 0-3l-1.1-1.1a2.1 2.1 0 0 0-3 0L6.7 10.7a1.4 1.4 0 0 0 0 2l2.1 2.1a1.4 1.4 0 0 0 2 0Z",
                    1.75,
                ),
                IconShape::Path("M7.3 12.1 5.2 15.8l3.9-.2 1.2-1.2", 1.7),
                IconShape::Rect(4.0, 18.2, 16.0, 2.3, 1.15, 0.0),
            ],
        ),
        Icon::new(
            "undo",
            &[IconShape::Path(
                "M8.5 5.5 4.5 9.5l4 4M4.5 9.5h9a5 5 0 0 1 0 10H11",
                1.8,
            )],
        ),
        Icon::new(
            "redo",
            &[IconShape::Path(
                "M15.5 5.5 19.5 9.5l-4 4M19.5 9.5h-9a5 5 0 0 0 0 10H13",
                1.8,
            )],
        ),
        Icon::new(
            "ocr",
            &[
                IconShape::Path(
                    "M4.5 8.5V6.2a1.7 1.7 0 0 1 1.7-1.7h2.3M15.5 4.5h2.3a1.7 1.7 0 0 1 1.7 1.7v2.3M19.5 15.5v2.3a1.7 1.7 0 0 1-1.7 1.7h-2.3M8.5 19.5H6.2a1.7 1.7 0 0 1-1.7-1.7v-2.3",
                    1.85,
                ),
                IconShape::Path("M8.2 9.2h7.6M8.2 12.2h7.6M8.2 15.2h5.2", 1.85),
            ],
        ),
        Icon::new(
            "translate",
            &[
                IconShape::Path("M4 6h9M8.5 4v2M6 6c.4 3.4 2.4 6.2 5.4 8M11 6c-.8 3.6-3.2 6.8-6.8 8.6", 1.75),
                IconShape::Path("M13.5 19.5 16.8 11l3.2 8.5M14.7 16.5h4.2", 1.75),
            ],
        ),
        Icon::new(
            "arrow-right",
            &[IconShape::Path("M4.5 12h15m-5.5-5.5 5.5 5.5-5.5 5.5", 1.9)],
        ),
        Icon::new(
            "arrow-down",
            &[IconShape::Path("M12 4.5v15m-5.5-5.5 5.5 5.5 5.5-5.5", 1.9)],
        ),
        Icon::new(
            "reload",
            &[IconShape::Path("M19.5 11a7.5 7.5 0 1 0-2.1 6.1M19.5 4.5v5.5h-5.5", 1.8)],
        ),
        Icon::new(
            "longshot",
            &[
                IconShape::Rect(5.25, 3.75, 13.5, 16.5, 2.8, 1.8),
                IconShape::Path("M12 7.5v9M9.2 13.8 12 16.6l2.8-2.8", 1.8),
            ],
        ),
        Icon::new(
            "crop",
            &[IconShape::Path(
                "M6 3v13a2 2 0 0 0 2 2h13M3 6h13a2 2 0 0 1 2 2v13",
                1.9,
            )],
        ),
        Icon::new(
            "longshot-stop",
            &[IconShape::Rect(6.5, 6.5, 11.0, 11.0, 2.5, 0.0)],
        ),
        Icon::new(
            "pin",
            &[IconShape::Path(
                "M14.5 4.2 19.8 9.5M15.4 5.1l-4.2 4.2-3.5.7-1.5 1.5 5.3 5.3 1.5-1.5.7-3.5 4.2-4.2M9.5 14.5 4.5 19.5",
                1.8,
            )],
        ),
        Icon::new(
            "save",
            &[IconShape::Path(
                "M12 4.2v10.3M8.5 11.2 12 14.7l3.5-3.5M5 14.5v3a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-3",
                1.8,
            )],
        ),
        Icon::new(
            "copy",
            &[
                IconShape::Rect(8.5, 8.0, 10.5, 11.8, 2.2, 1.85),
                IconShape::Path(
                    "M6.5 15.8H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h7.5a2 2 0 0 1 2 2v.4",
                    1.85,
                ),
            ],
        ),
        Icon::new(
            "cancle",
            &[IconShape::Path("M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5", 1.9)],
        ),
        Icon::new(
            "chevron",
            &[IconShape::Path("m7.5 10 4.5 4.5 4.5-4.5", 1.85)],
        ),
    ]
}
