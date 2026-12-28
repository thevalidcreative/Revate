# Third-party parts

- **FFmpeg** is run as a separate program and is licensed under the GPL, version 3 or later. The Windows and macOS apps include unmodified builds:
  - macOS: [jellyfin-ffmpeg 7.1.3-1](https://github.com/jellyfin/jellyfin-ffmpeg/releases/tag/v7.1.3-1), source in the same repository
  - Windows: [ffmpeg-static b6.1.1](https://github.com/eugeneware/ffmpeg-static/releases/tag/b6.1.1), source at [ffmpeg.org](https://ffmpeg.org/releases/)
- **Inter** (typeface in videos), SIL Open Font License 1.1, see [OFL.txt](./src-tauri/assets/fonts/OFL.txt).
- **Sansation** (typeface in the interface), SIL Open Font License 1.1.
- **MediaPipe Selfie Segmentation** by Google, Apache License 2.0, converted by [onnx-community](https://huggingface.co/onnx-community/mediapipe_selfie_segmentation). Finds the person in the webcam picture. Included as `person.onnx`.
- The portrait used in tests is a NASA photo of Eileen Collins, in the public domain.
- **Whisper** speech models by OpenAI, MIT. Downloaded on first use, not included.
- **Kokoro-82M** voice model by hexgrad, Apache License 2.0, converted by [onnx-community](https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX). Downloaded on first use, not included.
- **misaki** English pronunciation dictionaries by hexgrad, Apache License 2.0, from [hexgrad/misaki](https://github.com/hexgrad/misaki). Downloaded on first use, not included. Some rules in `src-tauri/src/ai/words.rs` follow its approach to word endings.
- **Supertonic 3** voices by Supertone, [BigScience Open RAIL-M](https://huggingface.co/Supertone/supertonic-3/blob/main/LICENSE), for voiceovers in other languages than English. Downloaded on first use, not included. Whoever uses these voices has to follow the use restrictions in Attachment A of that licence: among others, say that the voice is made by a computer, and do not deceive, harass or impersonate anybody. The steps in `src-tauri/src/ai/polyglot.rs` follow Supertone's [example code](https://github.com/supertone-inc/supertonic), MIT.
- **OPUS-MT** translation models by the Language Technology Research Group at the University of Helsinki, Apache License 2.0 (some also CC BY 4.0), converted by [Xenova](https://huggingface.co/Xenova). Downloaded on first use, not included.
- **ocrs** text recognition models, CC BY-SA 4.0. Downloaded on first use, not included.
- Rust and JavaScript libraries, under the licences stated in `src-tauri/Cargo.lock` and `pnpm-lock.yaml` packages.
