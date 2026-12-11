# Rust port against the Qt lexicon

`crates/tastra-core/examples/parity.rs` writes typing cases and the Rust
lexicon's answers; `qtprobe` (the Qt version's `locallexicon.cpp` alone)
answers the same cases. Any line of `diff` is a difference between the two.

```sh
cmake -S tools/parity -B /tmp/parity && cmake --build /tmp/parity
export PROBE_REPO=$PWD

# Glides: bundled lists only, 600 words per language (en, de, ru, uk).
cargo run --release -p tastra-core --example parity -- glide /tmp/glide.tsv > /tmp/glide-rust.tsv
/tmp/parity/qtprobe /tmp/glide.tsv | diff /tmp/glide-rust.tsv -

# Typing: Space, the per-keystroke preview, the strip and next words, with
# Hunspell dictionaries (en_US, de_DE or de_DE_frami, ru_RU, uk_UA).
export TASTRA_DICTIONARY_DIRS=/usr/share/hunspell PROBE_DICTIONARIES=/usr/share/hunspell
cargo run --release -p tastra-core --example parity -- typing /tmp/typing.tsv > /tmp/typing-rust.tsv
/tmp/parity/qtprobe /tmp/typing.tsv | diff /tmp/typing-rust.tsv -
```

2026-12-11 (LibreOffice dictionaries, Ubuntu's en_US): 2400 glides and
36 000 typing cases, no difference.
