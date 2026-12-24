// Stands in for yt-dlp in the tests. Compiled by tests/support/mod.rs and saved as
// <app data>/tools/yt-dlp. The video's address chooses what it does.
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let after = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    if args[0] == "--child" {
        // The "real program" behind yt-dlp's launcher: keeps writing until it is ended.
        loop {
            let _ = std::fs::write(&args[1], format!("{:?}", std::time::SystemTime::now()));
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let url = args.last().unwrap().clone();
    assert_eq!(args[args.len() - 2], "--", "the address must not be readable as an option");
    if url.contains("private") {
        eprintln!("WARNING: something\nERROR: [youtube] private: Video unavailable");
        std::process::exit(1);
    }
    if args.iter().any(|a| a == "--dump-json") {
        println!(r#"{{"webpage_url":"{url}","title":"One: a / b","duration":61.0}}"#);
        if url.contains("list=") {
            println!(r#"{{"url":"https://www.youtube.com/watch?v=second00000","title":"Two","playlist_title":"My list"}}"#);
        }
        return;
    }
    let path = |ext: &str| PathBuf::from(after("-o").unwrap().replace("%(title).150B [%(id)s]", "A title [id]").replace("%%", "%").replace("%(ext)s", ext));
    std::fs::write(path("args"), args.join("\n")).unwrap();
    if url.contains("nofile") {
        return;
    }
    let progress = |done: u64, total: &str| {
        println!("IDR-PROGRESS {done} {total} NA 1000.0");
        std::io::stdout().flush().unwrap();
    };
    std::fs::write(path("f137.mp4"), "video").unwrap();
    if url.contains("huge") {
        progress(10, "900000000000000");
        std::thread::sleep(Duration::from_secs(60));
    }
    if url.contains("slow") {
        progress(10, "100");
        std::process::Command::new(std::env::current_exe().unwrap()).arg("--child").arg(path("alive")).spawn().unwrap();
        std::thread::sleep(Duration::from_secs(60));
    }
    progress(100, "100"); // the video part
    progress(5, "50"); // then the audio part, counted from zero again
    progress(50, "50");
    std::fs::remove_file(path("f137.mp4")).unwrap();
    std::fs::write(path("mp4"), "video and audio").unwrap();
    println!("IDR-FILE {}", path("mp4").display());
}
