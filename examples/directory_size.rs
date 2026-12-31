//! Directory-size computation — the canonical tree fold.
//!
//! Each `Dir` has an own size and zero or more children. The total
//! size of a directory is its own size plus the sum of its
//! descendants'.
//!
//! Run with: `cargo run --example directory_size -p hylic`

use hylic::prelude::*;

struct Dir {
    name: String,
    own_size: u64,
    children: Vec<Dir>,
}

fn main() {
    // A small filesystem tree. In a real program this would come
    // from `std::fs::read_dir` or similar.
    let root = Dir {
        name: "project".into(),
        own_size: 4_096,
        children: vec![
            Dir {
                name: "src".into(),
                own_size: 8_192,
                children: vec![
                    Dir {
                        name: "main.rs".into(),
                        own_size: 12_288,
                        children: vec![],
                    },
                    Dir {
                        name: "lib.rs".into(),
                        own_size: 6_144,
                        children: vec![],
                    },
                ],
            },
            Dir {
                name: "docs".into(),
                own_size: 2_048,
                children: vec![Dir {
                    name: "intro.md".into(),
                    own_size: 4_096,
                    children: vec![],
                }],
            },
            Dir {
                name: "Cargo.toml".into(),
                own_size: 1_024,
                children: vec![],
            },
        ],
    };

    // ψ: the directories in a directory.
    let structure = treeish_in(|d: &Dir| &d.children[..]);

    // φ: a directory's own size, and that of each child.
    let sum = fold(
        |d: &&Dir| d.own_size,
        |total: &mut u64, r: u64| *total += r,
        |total| total,
    );

    let total = hylo(structure, sum).run(&Fused, &root);

    println!("Total size of '{}': {} bytes", root.name, total);
    assert_eq!(total, 4_096 + 8_192 + 12_288 + 6_144 + 2_048 + 4_096 + 1_024);
}
