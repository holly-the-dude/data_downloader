//! Live metadata only: no content archives are downloaded.
use library_usb_downloader::sources;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let requested = args.first().map(String::as_str).unwrap_or("all");
    let selected = if requested == "all" {
        sources::SOURCES.to_vec()
    } else {
        vec![requested]
    };
    let mut failed = false;
    for source in selected {
        let mut rows = Vec::new();
        match sources::discover(source, |page| rows.extend(page)) {
            Ok(warnings) => {
                println!(
                    "{source}: {} files, {} warnings",
                    rows.len(),
                    warnings.len()
                );
                for warning in warnings {
                    eprintln!("{warning}");
                }
                if rows.is_empty() {
                    failed = true;
                }
                if args.iter().any(|a| a == "--resolve") {
                    if let Some(mut row) = rows.into_iter().next() {
                        match sources::resolve(&mut row) {
                            Ok(()) => println!(
                                "  {}: {} exact bytes; SHA256={} MD5={}",
                                row.filename, row.size, row.sha256, row.md5
                            ),
                            Err(e) => {
                                eprintln!("  metadata: {e}");
                                failed = true;
                            }
                        }
                    }
                }
            }
            Err(error) => {
                eprintln!("{source}: {error}");
                failed = true;
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
}
