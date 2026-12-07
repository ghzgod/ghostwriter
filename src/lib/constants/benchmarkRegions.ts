/**
 * Where each language's accuracy scores were recorded. The catalog scores
 * come from the FLEURS test split, which holds one regional variety per
 * language (English is en_us, Spanish es_419, Portuguese pt_br and so on), so
 * the Models page names that region instead of implying every accent.
 * Keyed by the app's language codes; the value is a region code that
 * `Intl.DisplayNames` understands.
 */
const FLEURS_REGION: Record<string, string> = {
  af: "ZA",
  am: "ET",
  ar: "EG",
  as: "IN",
  ast: "ES",
  az: "AZ",
  be: "BY",
  bg: "BG",
  bn: "IN",
  bs: "BA",
  ca: "ES",
  ceb: "PH",
  ckb: "IQ",
  cs: "CZ",
  cy: "GB",
  da: "DK",
  de: "DE",
  el: "GR",
  en: "US",
  es: "419",
  et: "EE",
  fa: "IR",
  ff: "SN",
  fi: "FI",
  fil: "PH",
  fr: "FR",
  ga: "IE",
  gl: "ES",
  gu: "IN",
  ha: "NG",
  he: "IL",
  hi: "IN",
  hr: "HR",
  hu: "HU",
  hy: "AM",
  id: "ID",
  ig: "NG",
  is: "IS",
  it: "IT",
  ja: "JP",
  jv: "ID",
  ka: "GE",
  kam: "KE",
  kea: "CV",
  kk: "KZ",
  km: "KH",
  kn: "IN",
  ko: "KR",
  ky: "KG",
  lb: "LU",
  lg: "UG",
  ln: "CD",
  lo: "LA",
  lt: "LT",
  luo: "KE",
  lv: "LV",
  mi: "NZ",
  mk: "MK",
  ml: "IN",
  mn: "MN",
  mr: "IN",
  ms: "MY",
  mt: "MT",
  my: "MM",
  nb: "NO",
  ne: "NP",
  nl: "NL",
  no: "NO",
  nso: "ZA",
  ny: "MW",
  oc: "FR",
  om: "ET",
  or: "IN",
  pa: "IN",
  pl: "PL",
  ps: "AF",
  pt: "BR",
  ro: "RO",
  ru: "RU",
  sd: "IN",
  sk: "SK",
  sl: "SI",
  sn: "ZW",
  so: "SO",
  sr: "RS",
  sv: "SE",
  sw: "KE",
  ta: "IN",
  te: "IN",
  tg: "TJ",
  th: "TH",
  tl: "PH",
  tr: "TR",
  uk: "UA",
  umb: "AO",
  ur: "PK",
  uz: "UZ",
  vi: "VN",
  wo: "SN",
  xh: "ZA",
  yo: "NG",
  yue: "HK",
  zh: "CN",
  zu: "ZA",
};

/** The region a language's scores were recorded in, or null if unknown. */
export const benchmarkRegion = (code: string): string | null =>
  FLEURS_REGION[code.toLowerCase().split(/[-_]/)[0]] ?? null;

/**
 * "English (US)", "Spanish (Latin America)": the language with the short name
 * of the region its scores were recorded in, in the UI language.
 */
export const benchmarkLabel = (
  languageLabel: string,
  code: string,
  uiLanguage: string,
): string => {
  const region = benchmarkRegion(code);
  if (!region) return languageLabel;
  let regionName = region;
  try {
    regionName =
      new Intl.DisplayNames([uiLanguage], {
        type: "region",
        style: "short",
      }).of(region) ?? region;
  } catch {
    // An engine without DisplayNames keeps the bare code.
  }
  return `${languageLabel} (${regionName})`;
};

/**
 * The code to draw a flag for: the language in its recorded region
 * ("en-US"), or "auto" (a globe) when the region is not one country, such as
 * Latin America.
 */
export const benchmarkFlagCode = (code: string): string => {
  const region = benchmarkRegion(code);
  if (!region) return code;
  return /^\d+$/.test(region) ? "auto" : `${code.split(/[-_]/)[0]}-${region}`;
};
