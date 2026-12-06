#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    Square,
    Circle,
    Diamond,
    Ellipse,
    Hexagon,
    Pentagon,
    Rectangle,
    Star,
    Triangle,
}

impl Shape {
    pub const NAMES: [(&str, Self); 10] = [
        ("square", Self::Square),
        ("circle", Self::Circle),
        ("diamond", Self::Diamond),
        ("ellipse", Self::Ellipse),
        ("hexagon", Self::Hexagon),
        ("pentagon", Self::Pentagon),
        ("rectangle", Self::Rectangle),
        ("star", Self::Star),
        ("triangle", Self::Triangle),
        ("oval", Self::Ellipse),
    ];

    pub fn name(self) -> &'static str {
        Self::NAMES
            .iter()
            .find(|(_, shape)| *shape == self)
            .unwrap()
            .0
    }

    pub const fn uses_both_radii(self) -> bool {
        matches!(self, Self::Rectangle | Self::Ellipse)
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .find_map(|(label, shape)| label.eq_ignore_ascii_case(name).then_some(*shape))
    }

    pub fn contains(self, x: f64, z: f64) -> bool {
        const TRIANGLE: [(f64, f64); 3] = [(1.0, 1.0), (-1.0, 1.0), (0.0, -1.0)];
        const HEXAGON: [(f64, f64); 6] = [
            (0.5, 0.866_025_403_784_438_6),
            (-0.5, 0.866_025_403_784_438_6),
            (-1.0, 0.0),
            (-0.5, -0.866_025_403_784_438_6),
            (0.5, -0.866_025_403_784_438_6),
            (1.0, 0.0),
        ];
        const PENTAGON: [(f64, f64); 5] = [
            (0.587_785_252_292_473_1, 0.809_016_994_374_947_5),
            (-0.587_785_252_292_473_1, 0.809_016_994_374_947_5),
            (-0.951_056_516_295_153_5, -0.309_016_994_374_947_4),
            (0.0, -1.0),
            (0.951_056_516_295_153_5, -0.309_016_994_374_947_4),
        ];

        let left_of = |(ax, az): (f64, f64), (bx, bz): (f64, f64)| {
            (bx - ax) * (z - az) > (bz - az) * (x - ax)
        };
        let inside = |vertices: &[(f64, f64)]| {
            vertices
                .iter()
                .zip(vertices.iter().cycle().skip(1))
                .all(|(&a, &b)| left_of(a, b))
        };
        match self {
            Self::Square | Self::Rectangle => true,
            Self::Circle | Self::Ellipse => x * x + z * z <= 1.0,
            Self::Diamond => x.abs() + z.abs() < 1.0,
            Self::Triangle => inside(&TRIANGLE),
            Self::Hexagon => inside(&HEXAGON),
            Self::Pentagon => inside(&PENTAGON),
            // The release accepts points inside at least four of the five diagonals.
            Self::Star => {
                PENTAGON
                    .iter()
                    .zip(PENTAGON.iter().cycle().skip(2))
                    .filter(|&(&a, &b)| left_of(a, b))
                    .count()
                    >= 4
            }
        }
    }
}
