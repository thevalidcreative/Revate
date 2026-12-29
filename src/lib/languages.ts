/** Languages text can be translated from. Mirrors `ai/translate.rs`. */
export const LANGUAGES: { code: string; name: string; into: boolean }[] = [
  ["en", "English"], ["es", "Spanish"], ["fr", "French"], ["de", "German"], ["pt", "Portuguese"],
  ["it", "Italian"], ["nl", "Dutch"], ["sv", "Swedish"], ["da", "Danish"], ["cs", "Czech"],
  ["ro", "Romanian"], ["ru", "Russian"], ["id", "Indonesian"], ["pl", "Polish", false],
  ["uk", "Ukrainian", false], ["fi", "Finnish", false], ["hu", "Hungarian", false],
  ["vi", "Vietnamese", false], ["ja", "Japanese", false], ["ko", "Korean", false],
  ["zh", "Chinese", false], ["hi", "Hindi", false], ["ar", "Arabic", false],
].map(([code, name, into = true]) => ({ code, name, into }) as { code: string; name: string; into: boolean });

/** Languages the voices speak. Mirrors `ai/polyglot.rs`. */
export const SPOKEN: [string, string][] = [
  ["en", "English"], ["ar", "Arabic"], ["bg", "Bulgarian"], ["hr", "Croatian"], ["cs", "Czech"],
  ["da", "Danish"], ["nl", "Dutch"], ["et", "Estonian"], ["fi", "Finnish"], ["fr", "French"],
  ["de", "German"], ["el", "Greek"], ["hi", "Hindi"], ["hu", "Hungarian"], ["id", "Indonesian"],
  ["it", "Italian"], ["ja", "Japanese"], ["ko", "Korean"], ["lv", "Latvian"], ["lt", "Lithuanian"],
  ["pl", "Polish"], ["pt", "Portuguese"], ["ro", "Romanian"], ["ru", "Russian"], ["sk", "Slovak"],
  ["sl", "Slovenian"], ["es", "Spanish"], ["sv", "Swedish"], ["tr", "Turkish"], ["uk", "Ukrainian"],
  ["vi", "Vietnamese"],
];

/** Voices that speak every language in `SPOKEN`. */
export const VOICES_ALL: [string, string][] = [
  ["woman1", "Woman 1"], ["woman2", "Woman 2"], ["woman3", "Woman 3"], ["woman4", "Woman 4"], ["woman5", "Woman 5"],
  ["man1", "Man 1"], ["man2", "Man 2"], ["man3", "Man 3"], ["man4", "Man 4"], ["man5", "Man 5"],
];

export const speaksAll = (voice: string) => VOICES_ALL.some(([id]) => id === voice);
