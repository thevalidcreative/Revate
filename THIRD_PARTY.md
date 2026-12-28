# Third-party parts

- **FFmpeg** is run as a separate program and is licensed under the GPL, version 3 or later. The Windows and macOS apps include unmodified builds:
  - macOS: [jellyfin-ffmpeg 7.1.3-1](https://github.com/jellyfin/jellyfin-ffmpeg/releases/tag/v7.1.3-1), source in the same repository
  - Windows: [ffmpeg-static b6.1.1](https://github.com/eugeneware/ffmpeg-static/releases/tag/b6.1.1), source at [ffmpeg.org](https://ffmpeg.org/releases/)
- **Inter** (typeface in videos), SIL Open Font License 1.1, see [OFL.txt](./src-tauri/assets/fonts/OFL.txt).
- **Sansation** (typeface in the interface), SIL Open Font License 1.1.
- **MediaPipe Selfie Segmentation** by Google, Apache License 2.0, converted by [onnx-community](https://huggingface.co/onnx-community/mediapipe_selfie_segmentation). Finds the person in the webcam picture. Included as `person.onnx`.
- The portrait used in tests is a NASA photo of Eileen Collins, in the public domain.
- **Whisper** speech models by OpenAI, MIT. Downloaded on first use, not included.
- **ocrs** text recognition models, CC BY-SA 4.0. Downloaded on first use, not included.
- Rust and JavaScript libraries, under the licences stated in `src-tauri/Cargo.lock` and `pnpm-lock.yaml` packages.
