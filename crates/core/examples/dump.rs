//! cargo run --example dump -- <library> [book_id]
use auris_core::{calibre::Library, clean, epub};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let lib = Library::open("main", &args[1])?;
    let only: Option<i64> = args.get(2).and_then(|s| s.parse().ok());
    let (mut ok, mut fail) = (0, 0);
    for book in lib.books()? {
        if only.is_some_and(|id| id != book.id) { continue; }
        let Some(path) = lib.format_path(&book, "EPUB") else { continue };
        let lang = book.languages.first().and_then(|l| clean::Lang::from_code(l)).unwrap_or(clean::Lang::Zh);
        let t = std::time::Instant::now();
        match epub::read(&path) {
            Ok(doc) => {
                let chs = clean::process(&doc, lang);
                let sents: usize = chs.iter().flat_map(|c| &c.paras).map(|p| p.sentences.len()).sum();
                let silent: usize = chs.iter().flat_map(|c| &c.paras).flat_map(|p| &p.sentences).filter(|s| s.tts.is_empty()).count();
                println!("{:>4} {:>3}ch {:>6}s {:>4}silent {:>5}ms  {}", book.id, chs.len(), sents, silent, t.elapsed().as_millis(), book.title);
                if only.is_some() {
                    for c in &chs { println!("  {}## {} ({} paras)", "  ".repeat(c.level as usize), c.title, c.paras.len()); }
                    for c in chs.iter().take(4) { for p in c.paras.iter().take(6) { for s in &p.sentences {
                        println!("    [{:?}] {}\n         -> {}", s.lang, s.raw, s.tts);
                    }}}
                }
                ok += 1;
            }
            Err(e) => { println!("{:>4} FAIL {}: {e:#}", book.id, book.title); fail += 1; }
        }
    }
    println!("ok {ok} fail {fail}");
    Ok(())
}
