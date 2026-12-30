//! Plural forms of whole numbers, by the rules of the Unicode CLDR.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plural {
    /// One form
    A,
    /// 1, others
    B,
    /// 0 and 1, others
    C,
    Ar,
    Cs,
    Cy,
    Fil,
    Ga,
    Gd,
    He,
    Is,
    Lt,
    Lv,
    Mt,
    Pl,
    Ro,
    Ru,
    Sl,
    Sr,
}

impl Plural {
    /// The numbers that show the forms in their order; the last form is the one for all other numbers.
    pub fn examples(self) -> &'static [u64] {
        use Plural::*;
        match self {
            A => &[5],
            B | C | Is => &[1, 5],
            Fil => &[1, 4],
            Ar => &[0, 1, 2, 3, 11, 100],
            Cs | Pl | Ru | Sr | Ro => &[1, 2, 20],
            Cy => &[0, 1, 2, 3, 6, 5],
            Ga => &[1, 2, 3, 7, 11],
            Gd => &[1, 2, 3, 20],
            He => &[1, 2, 5],
            Lt => &[1, 2, 10],
            Lv => &[0, 1, 2],
            Mt => &[1, 2, 3, 11, 20],
            Sl => &[1, 2, 3, 5],
        }
    }

    pub fn form(self, n: u64) -> usize {
        use Plural::*;
        let (ten, hundred) = (n % 10, n % 100);
        let teen = (11..=19).contains(&hundred);
        let few = (2..=4).contains(&ten) && !(12..=14).contains(&hundred);
        match self {
            A => 0,
            B => usize::from(n != 1),
            C => usize::from(n > 1),
            Is => usize::from(ten != 1 || hundred == 11),
            Fil => usize::from(!(1..=3).contains(&n) && matches!(ten, 4 | 6 | 9)),
            Ar => match (n, hundred) {
                (0..=2, _) => n as usize,
                (_, 3..=10) => 3,
                (_, 11..=99) => 4,
                _ => 5,
            },
            Cs => match n {
                1 => 0,
                2..=4 => 1,
                _ => 2,
            },
            Cy => match n {
                0..=3 => n as usize,
                6 => 4,
                _ => 5,
            },
            Ga => match n {
                1 | 2 => n as usize - 1,
                3..=6 => 2,
                7..=10 => 3,
                _ => 4,
            },
            Gd => match n {
                1 | 11 => 0,
                2 | 12 => 1,
                3..=10 | 13..=19 => 2,
                _ => 3,
            },
            He => match n {
                1 | 2 => n as usize - 1,
                _ => 2,
            },
            Lt => match ten {
                1 if !teen => 0,
                2..=9 if !teen => 1,
                _ => 2,
            },
            Lv => match ten {
                0 => 0,
                _ if teen => 0,
                1 => 1,
                _ => 2,
            },
            Mt => match (n, hundred) {
                (1 | 2, _) => n as usize - 1,
                (0, _) | (_, 3..=10) => 2,
                (_, 11..=19) => 3,
                _ => 4,
            },
            Pl => match n {
                1 => 0,
                _ if few => 1,
                _ => 2,
            },
            Ro => match (n, hundred) {
                (1, _) => 0,
                (0, _) | (_, 1..=19) => 1,
                _ => 2,
            },
            Ru | Sr => match ten {
                1 if hundred != 11 => 0,
                _ if few => 1,
                _ => 2,
            },
            Sl => match hundred {
                1 | 2 => hundred as usize - 1,
                3 | 4 => 2,
                _ => 3,
            },
        }
    }
}

#[test]
fn the_examples_show_every_form_in_order() {
    for language in crate::ALL {
        let forms: Vec<usize> = language
            .plural
            .examples()
            .iter()
            .map(|n| language.plural.form(*n))
            .collect();
        assert!(forms.iter().copied().eq(0..forms.len()), "{}: {forms:?}", language.code);
        assert!(
            (0..2000).all(|n| language.plural.form(n) < forms.len()),
            "{}",
            language.code
        );
    }
    let forms = |p: Plural, all: &[u64]| all.iter().map(|n| p.form(*n)).collect::<Vec<_>>();
    assert_eq!(
        forms(Plural::Ru, &[1, 21, 11, 4, 14, 24, 0, 111]),
        [0, 0, 2, 1, 2, 1, 2, 2]
    );
    assert_eq!(forms(Plural::Ar, &[0, 2, 7, 103, 50, 200, 102]), [0, 2, 3, 3, 4, 5, 5]);
    assert_eq!(forms(Plural::Pl, &[1, 21, 22, 12]), [0, 2, 1, 2]);
    assert_eq!(forms(Plural::Ro, &[1, 0, 19, 20, 101, 119]), [0, 1, 1, 2, 1, 1]);
}
