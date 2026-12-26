//! Fills an empty folder with notes to try the app with: `cargo run -p hayai-notes --example many -- /tmp/notes 10000`

use std::{fs, path::Path, time::{Duration, SystemTime}};

const FOLDERS: [&str; 9] = ["Inbox", "Work", "Work/Meetings", "Work/Roadmap", "Kitchen", "Travel", "Travel/Japan", "Reading", "Garden"];
const TAGS: [&str; 10] = ["idea", "later", "home", "people", "recipe", "trip", "book", "money", "health", "urgent"];
const WORDS: &str = "the morning light falls across a quiet table where someone left tea and paper with small plans for spring rain on old stone steps we should ask about \
prices before friday and bring the blue notebook because every list grows while nobody looks at it again slowly river train window garden soup bread letter friend answer \
question winter music kitchen market corner walk evening colour measure project result summer mountain paint simple careful patient bright narrow";
const TOPICS: [&str; 16] = ["Plan for the week", "Notes on typography", "Bread with rye", "Call with Ines", "What to pack", "A better index", "Tomatoes on the balcony", "Ideas for the atlas",
    "Kyoto in four days", "Budget for the studio", "Letters to answer", "On patience", "Release checklist", "Soup for ten", "The long way home", "Questions for Hugo"];

struct Dice(u64);
impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as usize % n
    }
    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.below(all.len())]
    }
}

const FIRST: &str = "# Kyoto in four days

Slow mornings, one big thing a day, and *no* running between temples. The full list is in [the guide](https://example.org/kyoto), prices in `yen`. #trip #trip/japan

## Before we go

- [x] Rail passes, picked up at the airport
- [x] Ask **Ines** about the guest house near the river
- [ ] Book the garden visit, it needs a day in advance
  - [ ] Two people, the first slot in the morning
- [ ] Cash for the small places

## Day one

1. Walk up through the bamboo before eight, when it is still empty
2. Tea and something sweet at the bottom of the hill, then the long way back along the water until the bridge
3. Early dinner

> The garden is not finished when there is nothing more to add, but when there is nothing left to take away.

Things to remember:

- The bus takes coins only
- Shops close on ==Wednesday==, ~~not Tuesday~~
  - Except the one with the paper

```
06:40  Station
07:25  Arashiyama
```

---

See also *What to pack* and the photos at https://example.org/photos.
";

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(root), n) = (args.next(), args.next().and_then(|n| n.parse().ok()).unwrap_or(200usize)) else { return eprintln!("usage: many <folder> [how many]") };
    let root = Path::new(&root);
    // Never into somebody's own notes.
    if fs::read_dir(root).is_ok_and(|mut d| d.next().is_some()) {
        eprintln!("{} is not empty", root.display());
        std::process::exit(1);
    }
    FOLDERS.iter().for_each(|f| fs::create_dir_all(root.join(f)).unwrap());
    let (words, mut d): (Vec<&str>, _) = (WORDS.split_whitespace().collect(), Dice(42));
    let now = SystemTime::now();
    for i in 0..n {
        let (topic, folder) = (d.of(&TOPICS), if d.below(8) == 0 { "" } else { d.of(&FOLDERS) });
        let name = if i < TOPICS.len() { TOPICS[i].to_string() } else { format!("{topic} {i}") };
        let mut text = format!("# {name}\n\n");
        for p in 0..2 + d.below(7) {
            let sentence = |d: &mut Dice, least: usize| {
                let n = least + d.below(16);
                let s: Vec<&str> = (0..n).map(|_| d.of(&words)).collect();
                let s = s.join(" ");
                s[..1].to_uppercase() + &s[1..]
            };
            match d.below(6) {
                0 => (0..3 + d.below(4)).for_each(|_| text += &format!("- {}\n", sentence(&mut d, 3))),
                1 => (0..2 + d.below(4)).for_each(|k| text += &format!("- [{}] {}\n", if k < 2 { "x" } else { " " }, sentence(&mut d, 3))),
                2 if p > 0 => text += &format!("## {}\n\n{}.\n", d.of(&TOPICS), sentence(&mut d, 12)),
                3 => text += &format!("> {}.\n", sentence(&mut d, 8)),
                _ => text += &format!("{}. {}, **{}** and *{}*. {}.\n", sentence(&mut d, 8), sentence(&mut d, 6), d.of(&words), d.of(&words), sentence(&mut d, 10)),
            }
            text.push('\n');
        }
        (0..d.below(3)).for_each(|_| text += &format!("#{} ", d.of(&TAGS)));
        let (path, ago) = match i {
            0 => (root.join("Travel/Japan/Kyoto in four days.md"), 60),
            _ => (root.join(folder).join(format!("{name}.md")), 400 + (i * i / 40 + i * 1500) as u64 + d.below(900) as u64),
        };
        fs::write(&path, if i == 0 { FIRST } else { &text }).unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_modified(now - Duration::from_secs(ago)).unwrap();
    }
    println!("{n} notes in {}", root.display());
}
