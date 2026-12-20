use super::{Icon, IconShape};

pub fn definitions() -> Vec<Icon> {
    vec![
        Icon::new("check", &[IconShape::Path("M5 12 9.5 16.5 19 6.5", 2.4)]),
        Icon::new(
            "pipette",
            &[IconShape::Path(
                "M14 6 17.5 2.5a2.8 2.8 0 0 1 4 4L18 10M11 4l9 9M12.5 5.5 3 15v3l-1 3 3-1h3l9.5-9.5M7 15l6-6",
                1.7,
            )],
        ),
        Icon::new(
            "grip",
            &[
                IconShape::Rect(8.5, 5.5, 2.0, 2.0, 0.0),
                IconShape::Rect(13.5, 5.5, 2.0, 2.0, 0.0),
                IconShape::Rect(8.5, 11.0, 2.0, 2.0, 0.0),
                IconShape::Rect(13.5, 11.0, 2.0, 2.0, 0.0),
                IconShape::Rect(8.5, 16.5, 2.0, 2.0, 0.0),
                IconShape::Rect(13.5, 16.5, 2.0, 2.0, 0.0),
            ],
        ),
        Icon::new(
            "shape-rectangle",
            &[IconShape::Rect(3.5, 5.5, 17.0, 13.0, 1.8)],
        ),
        Icon::new("shape-circle", &[IconShape::Circle(12.0, 12.0, 7.6, 1.8)]),
        Icon::new(
            "shape-ellipse",
            &[IconShape::Path(
                "M3.5 12C3.5 8.9 7.3 6.4 12 6.4C16.7 6.4 20.5 8.9 20.5 12C20.5 15.1 16.7 17.6 12 17.6C7.3 17.6 3.5 15.1 3.5 12Z",
                1.8,
            )],
        ),
        Icon::new(
            "shape-square",
            &[IconShape::Rect(4.5, 4.5, 15.0, 15.0, 1.8)],
        ),
        Icon::new("shape-line", &[IconShape::Path("M5.5 18.5 18.5 5.5", 1.85)]),
        Icon::new(
            "shape-arrow",
            &[IconShape::Path("M6 18 18 6M10.5 6H18v7.5", 1.85)],
        ),
        Icon::new(
            "pen",
            &[
                IconShape::Path("M4.5 19.5 6 14.4 16 4.4 19.6 8 9.6 18 4.5 19.5Z", 1.8),
                IconShape::Path("M13.6 6.8 17.2 10.4", 1.7),
            ],
        ),
        Icon::new(
            "mark",
            &[IconShape::Path("M5.5 6.2h13M12 6.2v12.2M9.2 18.4h5.6", 1.95)],
        ),
        Icon::new(
            "number",
            &[
                IconShape::Rect(4.2, 4.2, 15.6, 15.6, 1.75),
                IconShape::Path("M10.6 9.6 12.3 8.2v7.6M10.4 15.8h3.6", 1.7),
            ],
        ),
        Icon::new(
            "effects",
            &[
                IconShape::Rect(5.0, 5.0, 3.8, 3.8, 0.0),
                IconShape::Rect(10.1, 5.0, 3.8, 3.8, 0.0),
                IconShape::Rect(15.2, 5.0, 3.8, 3.8, 0.0),
                IconShape::Rect(5.0, 10.1, 3.8, 3.8, 0.0),
                IconShape::Rect(10.1, 10.1, 3.8, 3.8, 0.0),
                IconShape::Rect(15.2, 10.1, 3.8, 3.8, 0.0),
                IconShape::Rect(5.0, 15.2, 3.8, 3.8, 0.0),
                IconShape::Rect(10.1, 15.2, 3.8, 3.8, 0.0),
                IconShape::Rect(15.2, 15.2, 3.8, 3.8, 0.0),
            ],
        ),
        Icon::new(
            "blur",
            &[
                IconShape::Path(
                    "M12 3.8C12 3.8 18 10.4 18 14.2a6 6 0 1 1-12 0C6 10.4 12 3.8 12 3.8Z",
                    1.75,
                ),
                IconShape::Path("M9.4 14.3a2.7 2.7 0 0 0 2.6 2.7", 1.5),
            ],
        ),
        Icon::new(
            "eraser",
            &[
                IconShape::Path("M4.5 14.5 14 5 19.5 10.5 10.5 19.5H7.2L4.5 16.8Z", 1.75),
                IconShape::Path("M9.8 9.7 14.3 14.2M6 19.5h13.5", 1.75),
            ],
        ),
        Icon::new(
            "highlight",
            &[
                IconShape::Path("M10.5 15 18.5 7 15 3.5 7 11.5 10.5 15Z", 1.7),
                IconShape::Path("M7.3 12.1 5.2 15.8l3.9-.2 1.2-1.2", 1.65),
                IconShape::Rect(4.0, 18.4, 16.0, 2.2, 0.0),
            ],
        ),
        Icon::new(
            "undo",
            &[IconShape::Path("M8.5 5.5 4.5 9.5l4 4M4.5 9.5h10v8h-4", 1.8)],
        ),
        Icon::new(
            "redo",
            &[IconShape::Path("M15.5 5.5 19.5 9.5l-4 4M19.5 9.5h-10v8h4", 1.8)],
        ),
        Icon::new(
            "ocr",
            &[
                IconShape::Path(
                    "M4.5 8.5V4.5h4M15.5 4.5h4v4M19.5 15.5v4h-4M8.5 19.5h-4v-4",
                    1.8,
                ),
                IconShape::Path("M8.2 9.2h7.6M8.2 12.2h7.6M8.2 15.2h5.2", 1.8),
            ],
        ),
        Icon::new(
            "longshot",
            &[
                IconShape::Rect(5.25, 3.75, 13.5, 16.5, 1.75),
                IconShape::Path("M12 7.5v9M9.2 13.8 12 16.6l2.8-2.8", 1.75),
            ],
        ),
        Icon::new(
            "crop",
            &[IconShape::Path("M6 3v15h15M3 6h15v15", 1.85)],
        ),
        Icon::new(
            "longshot-stop",
            &[IconShape::Rect(6.5, 6.5, 11.0, 11.0, 0.0)],
        ),
        Icon::new(
            "pin",
            &[IconShape::Path(
                "M14.5 4.2 19.8 9.5M15.4 5.1l-4.2 4.2-3.5.7-1.5 1.5 5.3 5.3 1.5-1.5.7-3.5 4.2-4.2M9.5 14.5 4.5 19.5",
                1.75,
            )],
        ),
        Icon::new(
            "save",
            &[IconShape::Path(
                "M12 4.2v10.3M8.5 11.2 12 14.7l3.5-3.5M5 14.5v5h14v-5",
                1.75,
            )],
        ),
        Icon::new(
            "copy",
            &[
                IconShape::Rect(8.5, 8.0, 10.5, 11.8, 1.8),
                IconShape::Path("M6.5 15.8H4V4h11.5v2.4", 1.8),
            ],
        ),
        Icon::new(
            "cancle",
            &[IconShape::Path("M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5", 1.85)],
        ),
        Icon::new(
            "chevron",
            &[IconShape::Path("m7.5 10 4.5 4.5 4.5-4.5", 1.8)],
        ),
    ]
}
