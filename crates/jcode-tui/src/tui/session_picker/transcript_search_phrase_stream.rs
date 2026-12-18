// Streaming fallback for phrase matching in large transcripts.

use super::{CancellableReader, PhraseQuery, Source, source};
use serde::de::DeserializeSeed;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct PhraseSink<'a> {
    pub(super) phrase: &'a PhraseQuery,
    pub(super) best: usize,
    pub(super) cancel: &'a AtomicBool,
}

impl source::Sink for PhraseSink<'_> {
    fn text(&mut self, text: &str, source: Source) -> Result<(), &'static str> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err("search cancelled");
        }
        if source == Source::User {
            self.best = self.best.max(self.phrase.prompt_rank(text));
            if self.best == self.phrase.words.len() {
                return Err("search complete");
            }
        }
        Ok(())
    }
}

/// Stream a transcript too large for the text cache through a sink.
pub(super) fn stream_file<S: source::Sink>(path: &Path, sink: &mut S, cancel: &AtomicBool) {
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut reader = BufReader::with_capacity(
        64 * 1024,
        CancellableReader {
            reader: file,
            cancel,
        },
    );
    if path.extension().is_some_and(|ext| ext == "jsonl") {
        let mut line = Vec::new();
        while !cancel.load(Ordering::Relaxed) {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if let Err(error) = source::Walk::new(&mut *sink)
                        .deserialize(&mut serde_json::Deserializer::from_slice(&line))
                    {
                        crate::logging::debug(&format!(
                            "Skipping invalid transcript search record: {error}"
                        ));
                    }
                }
            }
        }
        return;
    }
    let mut deserializer = serde_json::Deserializer::from_reader(reader);
    while source::Walk::new(&mut *sink)
        .deserialize(&mut deserializer)
        .is_ok()
    {}
}
