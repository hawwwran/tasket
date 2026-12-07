//! Agent names: short, distinct first names (plan section 5).

use rusqlite::{Connection, OptionalExtension};

const NAMES: &[&str] = &[
    "Paul", "Ada", "Milo", "Vera", "Otto", "Iris", "Hugo", "Nina", "Leo", "Mia", "Theo", "Lena",
    "Felix", "Clara", "Oscar", "Ruby", "Ivan", "Zoe", "Max", "Eva", "Liam", "Nora", "Finn", "Lily",
    "Emil", "Rosa", "Hans", "Ella", "Karl", "Anna", "Jonas", "Sara", "Erik", "Lara", "Tom", "Ida",
    "Adam", "Alma", "Ben", "Cleo", "Dan", "Dora", "Eli", "Enzo", "Fay", "Gus", "Hana", "Ira",
    "Jack", "Jade", "Kai", "Kim", "Lars", "Luca", "Mara", "Mark", "Ned", "Noa", "Olga", "Omar",
    "Pia", "Remy", "Rita", "Ron", "Sam", "Sean", "Tara", "Tess", "Ugo", "Uma", "Val", "Wade",
    "Wes", "Yara", "Yuri", "Zack", "Abel", "Alba", "Alec", "Amos", "Arlo", "Bea", "Cara", "Dax",
    "Dina", "Edda", "Ezra", "Fern", "Gaia", "Gil", "Gwen", "Hal", "Hedy", "Ian", "Ines", "Joel",
    "Juno", "Kurt", "Lev", "Lou", "Mae", "Mats", "Mika", "Nell", "Nico", "Opal", "Rafe", "Rhea",
    "Roy", "Saul", "Sky", "Teo", "Tim", "Tove", "Una", "Vito", "Wren", "Yves", "Zara", "Zeno",
    "Bram", "Cass", "Dag", "Elsa", "Ezio", "Flo", "Greta", "Hank", "Iva", "Jens", "Kira", "Lior",
    "Lyle", "Mona", "Nils", "Orla", "Pip", "Quin", "Rolf", "Sven", "Thea", "Ulla", "Vida", "Walt",
    "Agnes", "Boris", "Cyril", "Dario", "Esme", "Frida",
];

/// The first name no agent has, searching from a place that depends on `seed`, so
/// that new agents do not all start at the top of the list.
pub(crate) fn pick(conn: &Connection, seed: &str) -> rusqlite::Result<String> {
    let start = fnv1a(seed) as usize % NAMES.len();
    for round in 1.. {
        for offset in 0..NAMES.len() {
            let base = NAMES[(start + offset) % NAMES.len()];
            let name = if round == 1 {
                base.to_owned()
            } else {
                format!("{base} {round}")
            };
            if !taken(conn, &name)? {
                return Ok(name);
            }
        }
    }
    unreachable!("the rounds never run out")
}

fn taken(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM agents WHERE name = ?1 COLLATE NOCASE",
            [name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn names_are_distinct() {
        let mut seen = HashSet::new();
        for name in NAMES {
            assert!(seen.insert(name.to_lowercase()), "{name} twice");
        }
        assert!(NAMES.len() >= 150, "{} names", NAMES.len());
    }
}
