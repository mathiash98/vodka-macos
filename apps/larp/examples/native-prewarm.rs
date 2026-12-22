//! Native producer for tools/macos/vodka.sh prewarm. Stdout is a binary pipe.
use std::io::{BufWriter, IsTerminal};
use std::path::PathBuf;

#[allow(dead_code)]
#[path = "../src/shader/containers.rs"]
mod containers;
#[path = "../src/translate/discovery.rs"]
mod discovery;
#[path = "../src/translate/input.rs"]
mod input;

use containers::MAX_FILE;
#[cfg(test)]
use containers::sources;

fn main() -> anyhow::Result<()> {
    let stdout = std::io::stdout();
    anyhow::ensure!(!stdout.is_terminal(), "native prewarm needs a shader pipe");
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(cache), Some(game), None) = (args.next(), args.next(), args.next()) else {
        anyhow::bail!("usage: native-prewarm CACHE GAME");
    };
    anyhow::ensure!(game.is_dir() && cache.is_dir(), "missing game or cache directory");
    let paths = [game, cache.join("pipelines/created-shaders.bin")];
    input::write_stream(BufWriter::with_capacity(128 * 1024, stdout.lock()), &paths, &cache)
}
