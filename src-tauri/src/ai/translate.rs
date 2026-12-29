//! Translating text between languages.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{ensure, Context, Result};
use rten::NodeId;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use unicode_normalization::UnicodeNormalization;

use super::pairs::{Pair, PAIRS};
use super::Model;

/// Sentences the search keeps in play at once.
const BEAMS: usize = 4;
/// Longest sentence, in word pieces. The models know 512 places.
const LONGEST: usize = 220;

/// A language: its code, its name, and whether text can be translated into it.
/// From all of them it can.
pub const LANGUAGES: [(&str, &str, bool); 23] = [
    ("en", "English", true),
    ("es", "Spanish", true),
    ("fr", "French", true),
    ("de", "German", true),
    ("pt", "Portuguese", true),
    ("it", "Italian", true),
    ("nl", "Dutch", true),
    ("sv", "Swedish", true),
    ("da", "Danish", true),
    ("cs", "Czech", true),
    ("ro", "Romanian", true),
    ("ru", "Russian", true),
    ("id", "Indonesian", true),
    // There is no small model that writes these well.
    ("fi", "Finnish", false),
    ("hu", "Hungarian", false),
    ("uk", "Ukrainian", false),
    ("vi", "Vietnamese", false),
    ("pl", "Polish", false),
    ("ja", "Japanese", false),
    ("ko", "Korean", false),
    ("zh", "Chinese", false),
    ("hi", "Hindi", false),
    ("ar", "Arabic", false),
];

pub fn name(code: &str) -> Option<&'static str> {
    LANGUAGES.iter().find(|(known, ..)| *known == code).map(|(_, name, _)| *name)
}

/// The language some text is written in, if it can be translated.
pub fn detect(text: &str) -> Option<&'static str> {
    use whatlang::Lang;
    Some(match whatlang::detect_lang(text)? {
        Lang::Eng => "en",
        Lang::Spa => "es",
        Lang::Fra => "fr",
        Lang::Deu => "de",
        Lang::Por => "pt",
        Lang::Ita => "it",
        Lang::Nld => "nl",
        Lang::Swe => "sv",
        Lang::Dan => "da",
        Lang::Fin => "fi",
        Lang::Ces => "cs",
        Lang::Hun => "hu",
        Lang::Ron => "ro",
        Lang::Rus => "ru",
        Lang::Ukr => "uk",
        Lang::Vie => "vi",
        Lang::Ind => "id",
        Lang::Pol => "pl",
        Lang::Jpn => "ja",
        Lang::Kor => "ko",
        Lang::Cmn => "zh",
        Lang::Hin => "hi",
        Lang::Ara => "ar",
        _ => return None,
    })
}

/// One model to run, and the mark that tells it which language to write.
struct Step {
    pair: &'static Pair,
    mark: Option<&'static str>,
}

/// The models that lead from one language to another, by way of English.
fn route(from: &str, to: &str) -> Result<Vec<Step>> {
    let find = |name: String| PAIRS.iter().find(|pair| pair.name == name);
    let mut steps = Vec::new();
    if from != "en" {
        let pair = find(format!("{from}-en")).or_else(|| ["pt", "ro"].contains(&from).then(|| find("ROMANCE-en".into()))?);
        steps.push(Step { pair: pair.context("Revate cannot translate from that language")?, mark: None });
    }
    if to != "en" {
        let mark = match to {
            "pt" => Some(">>pt_br<<"),
            "ro" => Some(">>ro<<"),
            _ => None,
        };
        let pair = find(if mark.is_some() { "en-ROMANCE".into() } else { format!("en-{to}") });
        steps.push(Step { pair: pair.context("Revate cannot translate into that language")?, mark });
    }
    ensure!(from != to, "that is already in {}", name(to).unwrap_or("that language"));
    Ok(steps)
}

/// The files needed to translate from one language to another.
pub fn needs(from: &str, to: &str) -> Result<Vec<&'static Model>> {
    Ok(route(from, to)?.iter().flat_map(|step| [&step.pair.reader, &step.pair.writer, &step.pair.words]).collect())
}

/// Translate each text. The models must be in `models` already.
pub fn translate(
    models: &Path,
    from: &str,
    to: &str,
    texts: &[String],
    cancel: &AtomicBool,
    mut progress: impl FnMut(f64),
) -> Result<Vec<String>> {
    let steps = route(from, to)?;
    let mut texts = texts.to_vec();
    let count = (texts.len() * steps.len()).max(1) as f64;
    for (i, step) in steps.iter().enumerate() {
        let translator = Translator::load(models, step)?;
        for j in 0..texts.len() {
            texts[j] = translator.text(&texts[j], cancel)?;
            progress((i * texts.len() + j + 1) as f64 / count);
        }
    }
    Ok(texts)
}

/// Split text where sentences end.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut now = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        now.push(if c.is_whitespace() { ' ' } else { c });
        let next = chars.peek().copied();
        let ends = match c {
            '。' | '！' | '？' | '\n' => true,
            '.' | '!' | '?' | '…' | '।' | '؟' => {
                next.is_some_and(char::is_whitespace)
                    && !abbreviated(&now)
                    // "about 5 min. later" goes on.
                    && !chars.clone().find(|c| !c.is_whitespace()).is_some_and(char::is_lowercase)
            }
            _ => false,
        };
        if ends || next.is_none() {
            let sentence = now.trim();
            if !sentence.is_empty() {
                out.push(sentence.into());
            }
            now.clear();
        }
    }
    out
}

/// Whether the dot at the end belongs to a short form such as "Dr." or "J.".
fn abbreviated(text: &str) -> bool {
    let word = text.trim_end_matches('.').rsplit(|c: char| c.is_whitespace()).next().unwrap_or_default();
    text.ends_with('.')
        && (["Mr", "Mrs", "Ms", "Dr", "Prof", "St", "vs", "etc", "e.g", "i.e", "No", "Sr", "Sra", "Nr"].contains(&word)
            || (word.chars().count() == 1 && word.chars().all(char::is_uppercase)))
}

/// The model's word pieces.
struct Pieces {
    list: Vec<String>,
    /// Number and likelihood of each.
    known: HashMap<String, (i32, f32)>,
    longest: usize,
}

impl Pieces {
    fn load(path: &Path) -> Result<Self> {
        #[derive(serde::Deserialize)]
        struct File {
            model: Unigram,
        }
        #[derive(serde::Deserialize)]
        struct Unigram {
            vocab: Vec<(String, f32)>,
        }
        let file: File = serde_json::from_slice(&std::fs::read(path)?)?;
        let list: Vec<String> = file.model.vocab.iter().map(|(piece, _)| piece.clone()).collect();
        let known: HashMap<_, _> =
            file.model.vocab.into_iter().enumerate().map(|(i, (piece, score))| (piece, (i as i32, score))).collect();
        let longest = list.iter().map(|piece| piece.chars().count()).max().unwrap_or(1);
        Ok(Self { list, known, longest })
    }

    fn id(&self, piece: &str) -> Result<i32> {
        Ok(self.known.get(piece).with_context(|| format!("the translation model has no {piece}"))?.0)
    }

    /// The most likely way to build each word from pieces.
    fn encode(&self, text: &str) -> Vec<i32> {
        let unknown = self.known.get("<unk>").map_or(1, |known| known.0);
        let text: String = text.nfkc().collect();
        let mut out = Vec::new();
        for word in text.split_whitespace() {
            let word: Vec<char> = std::iter::once('▁').chain(word.chars()).collect();
            // For each length: the best score, and the last piece with its start.
            let mut best = vec![(f32::NEG_INFINITY, unknown, 0); word.len() + 1];
            best[0].0 = 0.0;
            for end in 1..=word.len() {
                for start in end.saturating_sub(self.longest)..end {
                    let piece: String = word[start..end].iter().collect();
                    let found = self.known.get(&piece).filter(|known| known.0 != unknown);
                    let (id, score) = match found {
                        Some((id, score)) => (*id, *score),
                        None if end - start == 1 => (unknown, -30.0),
                        None => continue,
                    };
                    let score = best[start].0 + score;
                    if score > best[end].0 {
                        best[end] = (score, id, start);
                    }
                }
            }
            let mut end = word.len();
            let from = out.len();
            while end > 0 {
                out.push(best[end].1);
                end = best[end].2;
            }
            out[from..].reverse();
        }
        out
    }

    fn decode(&self, ids: &[i32]) -> String {
        let text: String = ids
            .iter()
            .filter_map(|id| self.list.get(*id as usize))
            .filter(|piece| !piece.starts_with('<') || !piece.ends_with('>'))
            .map(String::as_str)
            .collect();
        text.replace('▁', " ").trim().to_string()
    }
}

struct Translator {
    reader: rten::Model,
    writer: rten::Model,
    pieces: Pieces,
    mark: Option<i32>,
    end: i32,
    start: i32,
    /// What the writer remembers between words: its input and output, and
    /// whether that changes with every word.
    memory: Vec<(NodeId, NodeId, bool)>,
}

/// A translation in the making.
#[derive(Clone)]
struct Draft {
    ids: Vec<i32>,
    score: f32,
}

impl Translator {
    fn load(models: &Path, step: &Step) -> Result<Self> {
        let open = |model: &Model| {
            rten::Model::load_file(models.join(model.file)).context("the translation model could not be loaded")
        };
        let (reader, writer) = (open(&step.pair.reader)?, open(&step.pair.writer)?);
        let pieces = Pieces::load(&models.join(step.pair.words.file))?;
        let mut memory = Vec::new();
        for id in writer.input_ids() {
            let info = writer.node_info(*id).context("the translation model is damaged")?;
            let Some(rest) = info.name().and_then(|name| name.strip_prefix("past_key_values")) else { continue };
            memory.push((*id, writer.node_id(&format!("present{rest}"))?, rest.contains("decoder")));
        }
        Ok(Self {
            mark: step.mark.map(|mark| pieces.id(mark)).transpose()?,
            end: pieces.id("</s>")?,
            start: pieces.id("<pad>")?,
            reader,
            writer,
            pieces,
            memory,
        })
    }

    fn text(&self, text: &str, cancel: &AtomicBool) -> Result<String> {
        let mut out: Vec<String> = Vec::new();
        for sentence in sentences(text) {
            if !sentence.chars().any(char::is_alphabetic) {
                out.push(sentence);
                continue;
            }
            let ids = self.pieces.encode(&sentence);
            for part in ids.chunks(LONGEST) {
                ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
                out.push(self.pieces.decode(&self.sentence(part)?));
            }
        }
        Ok(out.join(" "))
    }

    fn sentence(&self, ids: &[i32]) -> Result<Vec<i32>> {
        let ids: Vec<i32> = self.mark.into_iter().chain(ids.iter().copied()).chain([self.end]).collect();
        let most = ids.len() * 2 + 20;
        let (reader, writer) = (&self.reader, &self.writer);
        let count = ids.len();
        let mask = NdTensor::from_data([1, count], vec![1i32; count]);
        let input = NdTensor::from_data([1, count], ids);
        let inputs =
            vec![(reader.node_id("input_ids")?, input.view().into()), (reader.node_id("attention_mask")?, mask.view().into())];
        let meaning: Tensor<f32> = reader.run(inputs, reader.output_ids(), None)?.swap_remove(0).try_into()?;

        let mut drafts = vec![Draft { ids: vec![self.start], score: 0.0 }];
        let mut done: Option<Draft> = None;
        let mut memory: Vec<Tensor<f32>> = self.memory.iter().map(|_| Tensor::zeros(&[1, 8, 0, 64])).collect();
        let outputs: Vec<NodeId> =
            std::iter::once(writer.node_id("logits")?).chain(self.memory.iter().map(|(_, id, _)| *id)).collect();
        for step in 0..most {
            let n = drafts.len();
            let last = NdTensor::from_data([n, 1], drafts.iter().map(|d| d.ids[step]).collect::<Vec<_>>());
            let meaning = rows(&meaning, &vec![0; n]);
            let mask = NdTensor::from_data([n, count], vec![1i32; n * count]);
            let going = NdTensor::from_data([1], vec![(step > 0) as i32]);
            let mut inputs = vec![
                (writer.node_id("input_ids")?, last.view().into()),
                (writer.node_id("encoder_hidden_states")?, meaning.view().into()),
                (writer.node_id("encoder_attention_mask")?, mask.view().into()),
                (writer.node_id("use_cache_branch")?, going.view().into()),
            ];
            inputs.extend(self.memory.iter().zip(&memory).map(|((id, ..), value)| (*id, value.view().into())));
            let mut results = writer.run(inputs, &outputs, None)?.into_iter();
            let chances: Tensor<f32> = results.next().context("no translation")?.try_into()?;
            let mut chances = chances.to_vec();
            let size = chances.len() / n;

            // The best ways to go on from any draft.
            let mut next: Vec<(f32, usize, i32)> = Vec::new();
            for (row, chances) in chances.chunks_mut(size).enumerate() {
                chances[self.start as usize] = f32::NEG_INFINITY;
                let top = chances.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                let sum = top + chances.iter().map(|v| (v - top).exp()).sum::<f32>().ln();
                let mut best: Vec<usize> = (0..size).collect();
                best.select_nth_unstable_by(BEAMS * 2, |a, b| chances[*b].total_cmp(&chances[*a]));
                next.extend(best[..BEAMS * 2].iter().map(|i| (drafts[row].score + chances[*i] - sum, row, *i as i32)));
            }
            next.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut kept = Vec::new();
            let mut from = Vec::new();
            for (score, row, id) in next {
                if kept.len() == BEAMS {
                    break;
                }
                let mut draft = Draft { ids: drafts[row].ids.clone(), score };
                draft.ids.push(id);
                if id != self.end {
                    kept.push(draft);
                    from.push(row);
                } else if done.as_ref().is_none_or(|done| quality(&draft) > quality(done)) {
                    done = Some(draft);
                }
            }
            drafts = kept;
            // Longer ones only lose from here on, more or less.
            if done.as_ref().is_some_and(|done| quality(done) >= quality(&drafts[0])) {
                break;
            }
            for ((value, (.., changes)), new) in memory.iter_mut().zip(&self.memory).zip(results) {
                let new: Tensor<f32> = new.try_into()?;
                // What was read stays the same, and is only given at the start.
                *value = rows(if step == 0 || *changes { &new } else { value }, &from);
            }
        }
        let best = done.unwrap_or_else(|| drafts.swap_remove(0));
        Ok(best.ids.into_iter().filter(|id| *id != self.start && *id != self.end).collect())
    }
}

/// Likelihood for each piece, so that longer translations are not held back.
fn quality(draft: &Draft) -> f32 {
    draft.score / (draft.ids.len() - 1).max(1) as f32
}

/// Some rows of a tensor, in that order.
fn rows(tensor: &Tensor<f32>, wanted: &[usize]) -> Tensor<f32> {
    let mut shape = tensor.shape().to_vec();
    let size = tensor.len() / shape[0].max(1);
    let all = tensor.to_vec();
    let mut out = Vec::with_capacity(size * wanted.len());
    for row in wanted {
        out.extend_from_slice(&all[row * size..(row + 1) * size]);
    }
    shape[0] = wanted.len();
    Tensor::from_data(&shape, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_its_models() {
        for (code, _, into) in LANGUAGES {
            if code != "en" {
                assert_eq!(needs(code, "en").unwrap().len(), 3, "{code}");
                assert_eq!(needs("en", code).is_ok(), into, "{code}");
            }
        }
        assert_eq!(needs("ja", "pt").unwrap().len(), 6);
        assert!(needs("es", "es").is_err());
        assert!(needs("en", "en").is_err());
        assert!(needs("xx", "en").is_err());
    }

    #[test]
    fn sentences_end_where_people_stop() {
        assert_eq!(
            sentences("Ask Dr. Lee at 3.30 p.m. today. Is it live? Yes!\nGood。次です。"),
            ["Ask Dr. Lee at 3.30 p.m. today.", "Is it live?", "Yes!", "Good。", "次です。"]
        );
        assert_eq!(sentences("no end"), ["no end"]);
        assert!(sentences("  ").is_empty());
    }

    #[test]
    fn languages_are_recognised() {
        assert_eq!(detect("Click the button to add a new customer, then open the settings."), Some("en"));
        assert_eq!(detect("Haz clic en el botón para añadir un cliente nuevo y abre los ajustes."), Some("es"));
        assert_eq!(detect("Klicken Sie auf den Knopf, um einen neuen Kunden hinzuzufügen."), Some("de"));
        assert_eq!(detect("ボタンをクリックして、新しい顧客を追加します。"), Some("ja"));
    }

    #[test]
    fn words_are_built_from_the_likeliest_pieces() {
        let list = ["</s>", "<unk>", "▁", "▁open", "ing", "▁op", "ening", "s"];
        let scores = [0.0, 0.0, -5.0, -2.0, -2.0, -3.0, -4.0, -3.0];
        let known = list.iter().zip(scores).enumerate().map(|(i, (p, s))| (p.to_string(), (i as i32, s))).collect();
        let pieces = Pieces { list: list.map(String::from).to_vec(), known, longest: 6 };
        assert_eq!(pieces.encode("opening openings"), [3, 4, 3, 4, 7]);
        assert_eq!(pieces.encode("open é"), [3, 2, 1]);
        assert_eq!(pieces.decode(&[3, 4, 3, 0]), "opening open");
    }
}
