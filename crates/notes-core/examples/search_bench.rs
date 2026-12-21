use std::collections::HashSet;
use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use notes_core::search_index::SearchIndex;
use notes_core::store::{ListOpts, Store};
use notes_core::vault_links::link_names_of;
use serde_json::{Value, json};

const NOTES: usize = 50_000;
const FIRST_PAGE_ROWS: usize = 120;
const HUB_LINKS: usize = 400;
const WORDS: [&str; 40] = [
    "planning", "garden", "meeting", "budget", "travel", "recipe", "project", "review", "design", "notes", "idea", "draft", "letter", "family", "school", "running", "music",
    "reading", "kitchen", "repair", "invoice", "client", "release", "server", "weekly", "monthly", "summary", "question", "answer", "people", "world", "about", "with", "from",
    "into", "there", "their", "would", "could", "should",
];
const COMMON: [&str; 8] = ["the", "and", "of", "to", "a", "in", "is", "it"];
const TAGS: [&str; 12] = ["work", "home", "ideas", "later", "travel", "money", "health", "books", "music", "code", "school", "family"];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((self.0 >> 33) % u64::try_from(n).unwrap_or(1)).unwrap_or(0)
    }
}

fn id_of(i: usize) -> String {
    format!("{i:08x}-0000-4000-8000-000000000000")
}

fn body(rng: &mut Rng, i: usize) -> String {
    let words = 40 + rng.below(360);
    let mut out = String::new();
    for w in 0..words {
        if w > 0 {
            out.push(if rng.below(12) == 0 { '\n' } else { ' ' });
        }
        let r = rng.below(100);
        if r < 45 {
            out.push_str(COMMON[rng.below(COMMON.len())]);
        } else if r < 97 {
            out.push_str(WORDS[rng.below(WORDS.len())]);
        } else if r < 99 {
            out.push_str(&format!("[[{}]]", WORDS[rng.below(WORDS.len())]));
        } else {
            out.push_str(&format!("note://{}", id_of(rng.below(NOTES))));
        }
    }
    if i % 1000 == 7 {
        out.push_str(" bench");
    }
    if (1..=HUB_LINKS).contains(&i) {
        out.push_str(&format!(" see note://{}", id_of(0)));
    }
    out
}

fn library(rng: &mut Rng) -> Value {
    let notes: Vec<Value> = (0..NOTES)
        .map(|i| {
            let tags: Vec<&str> = (0..rng.below(3)).map(|_| TAGS[rng.below(TAGS.len())]).collect::<HashSet<_>>().into_iter().collect();
            let at = 1_700_000_000_000_i64 + i64::try_from(i).unwrap_or(0) * 60_000;
            json!({ "id": id_of(i), "title": if i % 3 == 0 { format!("{} {i}", WORDS[rng.below(WORDS.len())]) } else { String::new() }, "body": body(rng, i), "tags": tags, "createdAt": at, "updatedAt": at })
        })
        .collect();
    json!({ "schemaVersion": 2, "notes": notes, "folders": [], "vaults": [], "settings": {} })
}

fn ms(d: Duration) -> String {
    format!("{:.1} ms", d.as_secs_f64() * 1000.0)
}

fn main() {
    let dir = tempfile::Builder::new().prefix("search-bench-").tempdir().expect("a temp dir");
    let mut rng = Rng(20_261_221);
    fs::write(dir.path().join("notes.json"), library(&mut rng).to_string()).expect("write the library");
    let started = Instant::now();
    let store = Store::new(dir.path()).with_clock(Arc::new(|| 1_765_700_000_000)).load();
    println!("library: {} notes, loaded in {}", store.library.notes.len(), ms(started.elapsed()));

    let mut index = SearchIndex::start(dir.path());
    let started = Instant::now();
    index.sync(&store.library.notes);
    let posted = started.elapsed();
    assert!(index.wait_ready(Duration::from_secs(600)), "the first sync finishes");
    let synced = index.synced().expect("sync info");
    println!("first full sync: {} (posting {}, {} notes indexed)", ms(started.elapsed()), ms(posted), synced.size);

    for query in ["bench", "planning", "the"] {
        let opts = ListOpts { query: Some(query.to_owned()), ..ListOpts::default() };
        let mut best = (Duration::MAX, Duration::MAX, Duration::MAX, None, 0);
        for _ in 0..5 {
            let asked = Instant::now();
            let candidates = index.candidates(query).wait();
            let answered = asked.elapsed();
            let paged = Instant::now();
            let page = store.page(&opts, candidates.as_ref(), &[], FIRST_PAGE_ROWS);
            let page_took = paged.elapsed();
            let total = asked.elapsed();
            if total < best.2 {
                best = (answered, page_took, total, candidates.map(|c| c.len()), page.ids.len());
            }
        }
        let (answered, page_took, total, candidates, matches) = best;
        let shortlist = candidates.map_or_else(|| "none, every note checked".to_owned(), |c| c.to_string());
        println!("search {query:?}: candidates {} (shortlist {shortlist}), page {} ({matches} matches), total {}", ms(answered), ms(page_took), ms(total));
    }

    for query in ["bench", "the"] {
        let opts = ListOpts { query: Some(query.to_owned()), ..ListOpts::default() };
        let candidates = index.candidates(query).wait();
        let started = Instant::now();
        let listed = store.list(&opts, candidates.as_ref());
        let listed_took = started.elapsed();
        let started = Instant::now();
        let rows = store.rows_for(&listed.iter().take(FIRST_PAGE_ROWS).map(|n| n.id.clone()).collect::<Vec<_>>(), Some(query));
        println!("{query:?} split: list (check and sort) {}, {} rows with excerpts {}", ms(listed_took), rows.len(), ms(started.elapsed()));
    }

    let hub = id_of(0);
    let names = store.get(&hub).map(|n| link_names_of(n)).unwrap_or_default();
    let mut best = (Duration::MAX, Duration::MAX, 0);
    for _ in 0..5 {
        let started = Instant::now();
        let linking = index.incoming(&hub, &names).wait();
        let related = store.related(&hub, None, linking.as_ref()).expect("the hub note");
        let took = started.elapsed();
        let plain = Instant::now();
        let without = store.related(&hub, None, None).expect("the hub note");
        assert_eq!(related, without, "the index changes no answer");
        if took < best.0 {
            best = (took, plain.elapsed(), related.incoming.len());
        }
    }
    println!("related for a note with {} incoming links: {} through the index, {} without it", best.2, ms(best.0), ms(best.1));
}
