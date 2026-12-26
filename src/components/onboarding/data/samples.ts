import {
  isChinese,
  type ChineseScriptChoice,
} from "@/lib/utils/languageSuggestions";

type Mode = "hold" | "tap";

/** What the demo "dictates" per language: sample speech, so not in the i18n files. */
export const SAMPLE_SPEECH: ReadonlyArray<readonly [string, string]> = [
  [
    "it",
    "Possiamo spostare la revisione del design di domani alle tre? Vorrei un po' più di tempo per finire i prototipi.",
  ],
  [
    "ko",
    "내일 디자인 리뷰를 세 시로 옮길 수 있을까요? 시안을 마무리할 시간이 조금 더 필요해요.",
  ],
  ["zh-HK", "我哋聽日嘅設計評審可唔可以改到三點？我想多啲時間做完個原型。"],
  [
    "pt",
    "Podemos mudar a revisão de design de amanhã para as três? Quero um pouco mais de tempo para terminar os protótipos.",
  ],
  [
    "de",
    "Können wir die Design-Besprechung morgen auf drei Uhr verschieben? Ich brauche noch etwas Zeit für die Entwürfe.",
  ],
  ["zh-Hans", "我们明天的设计评审能改到三点吗？我想多一点时间把原型做完。"],
  [
    "ru",
    "Можем перенести завтрашний дизайн-ревью на три часа? Хочу ещё немного времени, чтобы доделать макеты.",
  ],
  [
    "fr",
    "Est-ce qu'on peut décaler la revue de design de demain à quinze heures ? J'aimerais un peu plus de temps pour finir les maquettes.",
  ],
  [
    "ja",
    "明日のデザインレビューを三時に変更できますか？モックアップを仕上げる時間が少し欲しいです。",
  ],
  ["zh-Hant", "我們明天的設計評審能改到三點嗎？我想多一點時間把原型做完。"],
  [
    "es",
    "Oye, ¿podemos mover la revisión de diseño de mañana a las tres? Quiero un poco más de tiempo para terminar las maquetas.",
  ],
];

const SPEECH_BY_CODE = new Map(SAMPLE_SPEECH);

const FALLBACK_ENGLISH: Record<Mode, string> = {
  tap: "Picnic in the park on Saturday, then dinner at Rosa's. Bring the blue blanket and the good speaker.",
  hold: "Yes! Running ten minutes late, save me a seat.",
};

const SENTENCE_BREAK = /(?<=[?？。！!.])\s*/;

/**
 * The language and sentence to show for a demo take. Hold reads the first
 * spoken language and tap the second; a language without a sample shows English.
 */
export const demoLine = (
  languages: string[],
  script: ChineseScriptChoice,
  mode: Mode,
): { language: string; text: string } => {
  const slot = Number(mode === "tap");
  const spoken = languages.length > 0 ? languages : ["en"];
  const language = spoken[slot % spoken.length];
  const speech = SPEECH_BY_CODE.get(isChinese(language) ? script : language);
  if (!speech) return { language: "en", text: FALLBACK_ENGLISH[mode] };
  const sentences = speech.split(SENTENCE_BREAK).filter(Boolean);
  return { language, text: sentences[slot % sentences.length] };
};
