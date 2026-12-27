/**
 * Copy rules for the English strings, run by `check:translations`.
 *
 * Control text (option labels, buttons, row labels, group and page titles,
 * tabs, menu items, dialog titles, notice titles) is Title Case. Hints,
 * descriptions, placeholders, tooltips and other prose are sentence case.
 * Every key must fall in one of the two classes below, or be listed in
 * `scripts/copy-prose-keys.txt`, so a new string cannot go unchecked.
 *
 * Pure functions only: the caller reads the files.
 */

export type Kind = "title" | "sentence" | "prose";

export interface Failure {
  key: string;
  text: string;
  problem: string;
  fix: string;
}

/** Lowercase in the middle of a title: articles, coordinating conjunctions and short prepositions. */
export const LOWER_WORDS = new Set([
  "a",
  "an",
  "the",
  "and",
  "but",
  "or",
  "nor",
  "for",
  "so",
  "yet",
  "to",
  "in",
  "on",
  "of",
  "at",
  "by",
  "up",
  "via",
  "per",
  "as",
]);

/** Words whose casing is fixed in every class (units, platform and product names). */
export const FIXED_CASING = new Set([
  "kHz",
  "macOS",
  "iOS",
  "iPhone",
  "iPad",
  "AirPods",
  "Wi-Fi",
  "GPU",
  "CPU",
  "URL",
  "API",
  "ID",
  "IDs",
  "MB/s",
  "ggml",
  "huggingface.co",
  "s",
  "h",
  "min",
  "pid",
  "hf_...",
  "sk-...",
  "Hugging",
  "Face",
  "Ghost",
  "Edit",
  "Bar",
  "Ghostwriter",
  "GitHub",
]);

/** Proper nouns that may be capitalized inside a sentence-case string. */
const PROPER_NOUNS = new Set([
  "Proofreading",
  "Ghostwriter",
  "Ghost",
  "Edit",
  "Bar",
  "English",
  "Hugging",
  "Face",
  "GitHub",
  "Whisper",
  "Parakeet",
  "Windows",
  "Apple",
  "Intelligence",
  "Silicon",
  "Tahoe",
  "System",
  "Settings",
  "Finder",
  "History",
  "Dictionary",
  "Transcribe",
  "Files",
  "Models",
  "Secure",
  "Input",
  "Linux",
  "Privacy",
  "Security",
  "Microphone",
  "Georgi",
  "Gerganov",
  "Simplified",
  "Traditional",
  "Taiwan",
  "Hong",
  "Kong",
  "Taiwanese",
  "Mandarin",
  "Cantonese",
  "Chinese",
  "Option",
  "Space",
  "Return",
  "Shift",
  "Ctrl",
  "Cmd",
  "Super",
  "Energy",
  "Saver",
  "Power",
  "Low",
  "Mode",
  "Read",
  "Enter",
  "Live",
  "Streaming",
  "Messages",
  "Releases",
  "Scores",
  "None",
  "Minimal",
]);

/** Title Case class: the key is control text. Checked after the sentence class. */
export const TITLE_PATTERNS: RegExp[] = [
  /\.options\.[^.]+$/,
  /\.(groups|sections|screens|packs|bindings)\.[^.]+(\.name)?$/,
  /^errors\..*Title$/,
  /^hfLink\.title\.[^.]+$/,
  /^onboarding\.models\.[^.]+\.name$/,
  /^onboarding\.permissions\.[^.]+\.name$/,
  /^onboarding\.welcome\.chinese\.zh-[A-Za-z]+$/,
  /^onboarding\.demo\.apps\.[^.]+$/,
  /^onboarding\.done\.panel\.(name|ready|languages|model|shortcut)$/,
  /^modelTable\.(roles|tags)\.(?!.*Title$)[^.]+$/,
  /^modelSelector\.status\.[^.]+$/,
  /^settings\.dictionary\.askPosition[A-Za-z]*$/,
  /^sidebar\.[^.]+$/,
  /^tray\.(settings|checkUpdates|copyLastTranscript|unloadModel|model|quit|cancel|language|autoLanguage|otherLanguages|downloadingUpdate)$/,
  /^(settings|hfToken|bugReport|appLanguage|theme|whatsNew|hfLink)\..*\.(title|label|heading)$/,
  /^(settings|hfToken|bugReport|appLanguage|theme|whatsNew)\.(title|label|heading)$/,
];

/** Title Case class, by exact key (buttons, row labels, group titles, dialog titles). */
export const TITLE_KEYS = new Set<string>([
  "settings.typing.copyOnly",
  "settings.history.retentionConfirm.entriesTitle_one",
  "settings.history.retentionConfirm.entriesTitle_other",
  "settings.history.retentionConfirm.entriesConfirm_one",
  "settings.history.retentionConfirm.entriesConfirm_other",
  "settings.history.retentionConfirm.recordingsTitle_one",
  "settings.history.retentionConfirm.recordingsTitle_other",
  "settings.history.retentionConfirm.recordingsConfirm_one",
  "settings.history.retentionConfirm.recordingsConfirm_other",
  "settings.history.retentionConfirm.failed",
  "settings.history.showOriginal",
  "settings.history.showFinal",
  "settings.history.updateRestarting",
  "errors.settingNotSaved",
  "settings.history.openRecordingsLabel",
  "settings.files.deleteTitle",
  "settings.debug.logDirectory.openLabel",
  "settings.about.appDataDirectory.openLabel",
  "common.openFolder",
  "common.showInFileExplorer",
  "common.showInFolder",
  "common.showNamedInFinder",
  "common.showNamedInFileExplorer",
  "common.showNamedInFolder",
  "common.openFolderError",
  "common.showFileError",
  "common.tryAgain",
  "settings.dictionary.cleanupTitle",
  "settings.dictionary.suggestedTitle",
  "settings.dictionary.dismiss",
  "settings.dictionary.onlyWithLabel",
  "settings.dictionary.clashTitle",
  "settings.dictionary.keepWord",
  "settings.dictionary.keepWords",
  "settings.dictionary.useWord",
  "settings.about.softwareUpdate.checking",
  "settings.about.softwareUpdate.noUpdates",
  "settings.recording.listening",
  "settings.appearance.ghostBar",
  "settings.restore.button",
  "settings.restore.cancel",
  "settings.restore.confirm",
  "settings.restore.resetRow",
  "settings.advanced.overlay.color.custom",
  "settings.general.appIcon.custom",
  "splash.wordsWritten",
  "splash.timeSaved",
  "splash.downloads",
  "splash.version",
  "splash.updated",
  "onboarding.migration.retry",
  "onboarding.migration.chooseAnother",
  "onboarding.migration.download",
  "onboarding.migration.continue",
  "onboarding.shell.back",
  "onboarding.shell.continue",
  "onboarding.permissions.allow",
  "onboarding.permissions.openSettings",
  "onboarding.welcome.languagesLabel",
  "onboarding.welcome.appLanguage",
  "onboarding.welcome.chinese.label",
  "onboarding.download.retryDownload",
  "onboarding.model.label",
  "onboarding.model.model",
  "onboarding.model.showAll",
  "onboarding.model.download",
  "onboarding.model.downloadInstead",
  "onboarding.demo.change",
  "onboarding.demo.cancel",
  "onboarding.demo.tryIt",
  "onboarding.try.finish",
  "onboarding.try.skip",
  "onboarding.try.highFive",
  "onboarding.done.finish",
  "modelTable.speed",
  "modelTable.size",
  "modelTable.accuracy",
  "modelTable.allLabel",
  "modelTable.missingLanguage",
  "modelTable.allLanguages",
  "modelTable.rubric.overall",
  "modelTable.rubric.speedName.0",
  "modelTable.rubric.speedName.1",
  "modelTable.rubric.speedName.2",
  "modelTable.rubric.speedName.3",
  "modelTable.rubric.speedName.4",
  "languagePicker.addAnother",
  "languagePicker.addLanguage",
  "modelSelector.custom",
  "modelSelector.streaming",
  "modelSelector.active",
  "modelSelector.modelReady",
  "modelSelector.modelError",
  "modelSelector.modelUnloaded",
  "modelSelector.noModelDownloadRequired",
  "modelSelector.noModel",
  "settings.general.speechModel",
  "settings.general.speech",
  "settings.general.shortcutsHeading",
  "settings.models.changeLanguages",
  "settings.models.showMore",
  "settings.models.showFewer",
  "settings.models.download",
  "settings.models.cancel",
  "settings.models.retiredNotice.delete",
  "settings.models.inUse",
  "settings.models.use",
  "settings.models.downloadAction",
  "settings.models.retry",
  "settings.models.notRated",
  "settings.models.deleteAction",
  "settings.models.scoresTitle",
  "settings.models.scoreLanguage",
  "settings.models.memoryTitle",
  "settings.cleanup.engineTitle",
  "settings.typing.entryTitle",
  "settings.typing.timingTitle",
  "settings.about.updatesTitle",
  "settings.about.supportTitle",
  "settings.dictionary.addTitle",
  "settings.models.addScoreLanguage",
  "settings.models.onThisComputer",
  "settings.models.recommended",
  "settings.models.allModels",
  "settings.models.allCount_one",
  "settings.models.allCount_other",
  "settings.models.back",
  "settings.models.huggingFace",
  "settings.models.deleteModel",
  "settings.sound.microphone.input",
  "settings.sound.channel.average",
  "settings.sound.channel.channel",
  "settings.sound.play",
  "settings.sound.soundsTitle",
  "settings.advanced.acceleration.gpuDevice.auto",
  "settings.cleanup.runsOn.built_in",
  "settings.cleanup.runsOn.own_server",
  "settings.cleanup.runsOn.provider",
  "settings.cleanup.power.any",
  "settings.cleanup.power.plugged_in",
  "settings.cleanup.power.battery",
  "settings.cleanup.test.run",
  "settings.cleanup.test.running",
  "settings.cleanup.test.passed",
  "settings.cleanup.test.failed",
  "settings.cleanup.test.inputLabel",
  "settings.cleanup.test.reset",
  "settings.cleanup.service.provider",
  "settings.cleanup.address",
  "settings.cleanup.speaks",
  "settings.cleanup.format.openai",
  "settings.cleanup.format.anthropic",
  "settings.cleanup.apiKey",
  "settings.cleanup.showKey",
  "settings.cleanup.hideKey",
  "settings.cleanup.model",
  "settings.cleanup.refresh",
  "settings.cleanup.prompt.saved",
  "settings.cleanup.prompt.new",
  "settings.cleanup.prompt.name",
  "settings.cleanup.prompt.text",
  "settings.cleanup.prompt.useBuiltIn",
  "settings.cleanup.prompt.save",
  "settings.cleanup.fail.waitUpTo",
  "settings.cleanup.fail.seconds_one",
  "settings.cleanup.fail.seconds_other",
  "settings.cleanup.fail.whatToType",
  "settings.cleanup.fail.dynamicWait",
  "settings.cleanup.fail.type_uncleaned",
  "settings.cleanup.fail.type_nothing",
  "settings.history.recordings",
  "settings.dictionary.folderNameLabel",
  "settings.history.retranscribe",
  "settings.history.cancelTranscription",
  "settings.history.delete",
  "settings.history.showMore",
  "settings.history.showLess",
  "settings.history.dropTitle",
  "settings.history.play",
  "settings.history.storage",
  "settings.history.recordingRetention.off",
  "settings.files.chooseFiles",
  "settings.files.recent",
  "settings.files.retry",
  "settings.files.export",
  "settings.files.exportTxt",
  "settings.files.exportMd",
  "settings.debug.liveLogs.live",
  "settings.debug.liveLogs.paused",
  "settings.debug.liveLogs.pause",
  "settings.debug.liveLogs.resume",
  "settings.debug.liveLogs.copied",
  "settings.debug.decisionLog.copied",
  "settings.debug.decisionLog.dictation",
  "settings.debug.decisionLog.textColumn",
  "settings.debug.whatsNewPreview.button",
  "settings.debug.onboardingPreview.exitButton",
  "settings.debug.onboardingPreview.choose",
  "settings.debug.onboardingRun.button",
  "settings.debug.modelMigration.button",
  "settings.debug.historyRetention.off",
  "settings.debug.historyRetention.forever",
  "settings.debug.historyRetention.last",
  "settings.debug.historyRetention.day1",
  "settings.debug.historyRetention.week1",
  "settings.debug.historyRetention.weeks2",
  "settings.debug.historyRetention.month1",
  "settings.debug.historyRetention.months3",
  "settings.debug.historyRetention.year1",
  "settings.debug.keyboardDiagnostic.run",
  "settings.debug.keyboardDiagnostic.secureInputLabel",
  "settings.debug.keyboardDiagnostic.keyDown",
  "settings.debug.keyboardDiagnostic.keyUp",
  "settings.debug.keyboardDiagnostic.flagsChanged",
  "settings.debug.keyboardDiagnostic.mouse",
  "settings.about.acknowledgments.ggml.licenses",
  "settings.dictionary.add",
  "settings.dictionary.priorityHigh",
  "settings.dictionary.priorityMedium",
  "settings.dictionary.priorityLow",
  "settings.dictionary.priorityAll",
  "settings.dictionary.priorityOnlyHigh",
  "settings.dictionary.priorityOnlyMedium",
  "settings.dictionary.priorityOnlyLow",
  "settings.dictionary.sortName",
  "settings.dictionary.sortHigh",
  "settings.dictionary.sortLow",
  "settings.dictionary.folderPriorityNone",
  "settings.dictionary.setPriority",
  "settings.dictionary.mergeInto",
  "settings.dictionary.conflictsTitle",
  "settings.dictionary.wordLabel",
  "settings.dictionary.heardLabel",
  "settings.dictionary.yourWords",
  "settings.dictionary.newFolder",
  "settings.dictionary.expandAll",
  "settings.dictionary.collapseAll",
  "settings.dictionary.folderIconNone",
  "settings.dictionary.moveTo",
  "settings.dictionary.notInFolder",
  "settings.dictionary.addToFolder",
  "settings.dictionary.addToFolderNamed",
  "settings.dictionary.select",
  "settings.dictionary.done",
  "settings.dictionary.selectAll",
  "settings.dictionary.setReplace",
  "settings.dictionary.deleteSelected",
  "settings.dictionary.deleteSelectedTitle_one",
  "settings.dictionary.deleteSelectedTitle_other",
  "settings.dictionary.spellingHint",
  "settings.dictionary.replaceAlways",
  "settings.dictionary.replaceWhenUnsure",
  "settings.dictionary.replaceByContext",
  "settings.dictionary.replaceLabel",
  "settings.dictionary.cancel",
  "settings.dictionary.save",
  "settings.dictionary.automatic",
  "settings.dictionary.closeMatch",
  "settings.dictionary.closeMatchOff",
  "settings.dictionary.closeMatchWhenUnsure",
  "settings.dictionary.closeMatchAlways",
  "settings.advanced.restartRemoval.off",
  "settings.advanced.restartRemoval.careful",
  "settings.advanced.restartRemoval.thorough",
  "settings.debug.updateChecks.automatic",
  "settings.debug.updateChecks.manual",
  "settings.debug.updateChecks.never",
  "settings.dictionary.recent",
  "settings.dictionary.thisWeek",
  "settings.dictionary.undo",
  "settings.dictionary.numbers.ordinals",
  "settings.dictionary.numbers.money",
  "settings.dictionary.numbers.percent",
  "settings.dictionary.numbers.times",
  "settings.dictionary.numbers.years",
  "settings.dictionary.numbers.phoneNumbers",
  "settings.dictionary.numbers.styleTitle",
  "settings.dictionary.numbers.spellNever",
  "settings.dictionary.numbers.spellNine",
  "settings.dictionary.numbers.spellTen",
  "settings.dictionary.numbers.spellHundred",
  "settings.dictionary.numbers.numberStyle",
  "settings.dictionary.numbers.styleLanguage",
  "settings.dictionary.numbers.off",
  "settings.dictionary.numbers.largeNumbers",
  "settings.dictionary.numbers.digitsTitle",
  "settings.dictionary.numbers.rulesTitle",
  "settings.dictionary.numbers.ruleAdd",
  "settings.dictionary.numbers.ruleDialogTitle",
  "settings.dictionary.numbers.ruleSaidLabel",
  "settings.dictionary.numbers.ruleTypedLabel",
  "settings.dictionary.numbers.remove",
  "settings.dictionary.numbers.keepTitle",
  "settings.dictionary.numbers.keepAdd",
  "settings.dictionary.numbers.keepRestore",
  "settings.dictionary.numbers.keepDialogTitle",
  "settings.dictionary.numbers.keepLabel",
  "settings.dictionary.marks.remove",
  "settings.dictionary.marks.lineBreak",
  "settings.dictionary.marks.spacingBefore",
  "settings.dictionary.marks.spacingAfter",
  "settings.dictionary.marks.spacingSpaced",
  "settings.dictionary.marks.add",
  "settings.dictionary.marks.dialogTitle",
  "settings.dictionary.marks.edit",
  "settings.dictionary.marks.editTitle",
  "settings.dictionary.marks.editSymbolTitle",
  "settings.dictionary.marks.save",
  "settings.dictionary.marks.saidLabel",
  "settings.dictionary.marks.typedLabel",
  "settings.dictionary.marks.spacingLabel",
  "settings.dictionary.askTitle",
  "settings.dictionary.askHowOften",
  "settings.dictionary.askLess",
  "settings.dictionary.askBalanced",
  "settings.dictionary.askMore",
  "settings.dictionary.askAnswerTime",
  "settings.dictionary.askCardPosition",
  "settings.dictionary.askPositionMiddle",
  "settings.dictionary.askPositionPill",
  "settings.dictionary.askPositionLeft",
  "settings.dictionary.askShowSample",
  "settings.dictionary.askCardLimit",
  "settings.dictionary.askSeconds",
  "settings.dictionary.askMinute",
  "settings.postProcessing.prompts.createNew",
  "settings.postProcessing.prompts.promptLabel",
  "settings.postProcessing.prompts.promptInstructions",
  "settings.postProcessing.prompts.updatePrompt",
  "settings.postProcessing.prompts.deletePrompt",
  "settings.postProcessing.prompts.createPrompt",
  "settings.postProcessing.prompts.cancel",
  "settings.postProcessing.api.model.refreshModels",
  "tray.updateTo",
  "footer.checkForUpdates",
  "settings.about.softwareUpdate.title",
  "settings.about.softwareUpdate.install",
  "settings.about.softwareUpdate.restart",
  "settings.about.versionHistory.installed",
  "settings.about.versionHistory.notInstalled",
  "footer.updateFailed",
  "footer.restartFailed",
  "footer.portableUpdateTitle",
  "footer.portableUpdateButton",
  "footer.portableUpdateBrowseButton",
  "common.choose",
  "common.delete",
  "common.close",
  "common.copy",
  "common.clear",
  "common.showInFinder",
  "errors.cleanupSkippedPercent",
  "secureInput.dismiss",
  "hfToken.test",
  "hfToken.show",
  "hfToken.hide",
  "hfToken.connect",
  "hfToken.change",
  "hfToken.rowLabel",
  "hfToken.getFull",
  "bugReport.titleLabel",
  "bugReport.descriptionLabel",
  "bugReport.includeDiagnostics",
  "bugReport.seeIncluded",
  "bugReport.continue",
  "hfLink.urlLabel",
  "hfLink.check",
  "hfLink.addAction",
  "hfLink.files",
  "hfLink.recommended",
  "hfLink.supported",
  "hfLink.checkAgain",
  "hfLink.acceptTerms",
  "settings.dictionary.patterns.title",
  "settings.dictionary.patterns.add",
  "settings.dictionary.patterns.addExample",
  "settings.dictionary.patterns.addTitle",
  "settings.dictionary.patterns.editTitle",
  "settings.dictionary.patterns.edit",
  "settings.dictionary.patterns.delete",
  "settings.dictionary.patterns.save",
  "settings.dictionary.patterns.nameLabel",
  "settings.dictionary.patterns.saidLabel",
  "settings.dictionary.patterns.typedLabel",
  "settings.dictionary.patterns.partsLabel",
  "settings.dictionary.patterns.kindOneWord",
  "settings.dictionary.patterns.kindName",
  "settings.dictionary.patterns.kindFewWords",
  "settings.dictionary.patterns.kindNumber",
  "settings.dictionary.patterns.kindWebAddress",
  "settings.dictionary.patterns.kindOneOf",
  "settings.dictionary.patterns.spokenSymbols",
  "settings.dictionary.patterns.lowercase",
  "settings.dictionary.patterns.regex",
  "settings.dictionary.patterns.onlyWhenLabel",
  "settings.dictionary.patterns.tryLabel",
  "settings.dictionary.patterns.matched",
  "settings.dictionary.patterns.noMatch",
]);

/** Sentence-case keys that the title patterns would otherwise catch. */
export const SENTENCE_KEYS = new Set<string>([
  "settings.models.retiredNotice.title",
]);

/**
 * Switch labels that read as a sentence (a verb phrase) are sentence case, as
 * in macOS System Settings: only the first word and proper nouns are
 * capitalized. A switch labeled with a noun phrase ("Dynamic Wait",
 * "AirPods Mode") stays Title Case and is not listed here. Every other row,
 * pop-up, button, menu item and title is Title Case.
 */
export const SWITCH_KEYS = new Set<string>([
  "settings.advanced.silence.cancelWhenNothingHeard.label",
  "settings.advanced.silence.stopWhenSilent.label",
  "settings.recording.instantStart.label",
  "settings.advanced.voiceActivityDetection.title",
  "settings.debug.pauseMediaWhileRecording.label",
  "settings.debug.muteWhileRecording.label",
  "settings.advanced.fillerWordRemoval.title",
  "settings.about.whatsNewUpdates.label",
  "settings.advanced.showTrayIcon.label",
  "settings.advanced.lazyStreamClose.label",
  "settings.advanced.autostart.label",
  "settings.advanced.longFormChunking.title",
  "settings.debug.appendTrailingSpace.label",
  "settings.general.keepClipboardCopy.label",
  "settings.advanced.languageDetection.title",
  "settings.dictionary.askToggle",
  "settings.dictionary.markReplaced",
  "settings.dictionary.learnEdits",
  "settings.dictionary.numbers.enabled",
  "settings.dictionary.marks.say",
  "settings.dictionary.marks.saySymbols",
  "settings.dictionary.marks.quote",
  "settings.dictionary.namesByContext",
]);

/** Sentence case class: the last key segment names hints, descriptions and the like. */
export const SENTENCE_PATTERNS: RegExp[] = [
  /(^|\.)(description|descriptions|body|why|tip|note|hint|intro|subtitle|tooltip|details|footnote|placeholder|caption)$/,
  /(Description|Hint|Placeholder|Tooltip|Note|Sub|Subtitle|Caption|Footnote|Details)$/,
  /^unsure\./,
  /\.descriptions\.[^.]+$/,
  /\.errors\.[^.]+$/,
  /^errors\.(?!.*Title$)[^.]+(\.[^.]+)?$/,
  /\.descriptor\.[^.]+$/,
];

/** Keys that head a group of rows. A group heading must not repeat a row label in the same group. */
export const GROUP_KEY_PATTERNS: RegExp[] = [
  /\.(groups|sections)\.[^.]+$/,
  /\.heading$/,
  /Heading$/,
  /^settings\.dictionary\.(askTitle|automatic|recent|numbers\.(title|styleTitle|digitsTitle|rulesTitle|keepTitle)|marks\.title)$/,
  /^settings\.sound\.soundsTitle$/,
  /^settings\.general\.speech$/,
  /^settings\.cleanup\.(models|service|server|fail|prompt)\.title$/,
  /^settings\.files\.recent$/,
  /^settings\.models\.(huggingFace|scoresTitle|memoryTitle)$/,
  /^settings\.(cleanup\.engineTitle|cleanup\.test\.title|beta\.title|dictionary\.addTitle)$/,
  /^settings\.typing\.(entryTitle|timingTitle)$/,
  /^settings\.about\.(updatesTitle|supportTitle)$/,
  /^settings\.about\.(acknowledgments|versionHistory)\.title$/,
];

/** Keys where a draft-sounding pattern is deliberate (a sample with a doubled word, a link fragment). */
export const DRAFT_EXEMPT_KEYS = new Set<string>([
  "settings.cleanup.test.sample",
  "settings.history.fixedNoteBefore",
  "settings.dictionary.numbers.phoneNumbersHint",
  "settings.dictionary.numbers.ruleSaidPlaceholder",
]);

export function flatten(
  obj: Record<string, unknown>,
  prefix = "",
  out: Record<string, string> = {},
): Record<string, string> {
  for (const [k, v] of Object.entries(obj)) {
    const key = prefix ? `${prefix}.${k}` : k;
    if (typeof v === "string") out[key] = v;
    else if (v && typeof v === "object" && !Array.isArray(v))
      flatten(v as Record<string, unknown>, key, out);
  }
  return out;
}

export function classify(key: string, prose: Set<string>): Kind | null {
  if (SWITCH_KEYS.has(key)) return "sentence";
  if (TITLE_KEYS.has(key)) return "title";
  if (SENTENCE_KEYS.has(key)) return "sentence";
  if (SENTENCE_PATTERNS.some((r) => r.test(key))) return "sentence";
  if (TITLE_PATTERNS.some((r) => r.test(key))) return "title";
  if (prose.has(key)) return "prose";
  return null;
}

const trimCore = (tok: string) =>
  tok.replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");

/** The Title Case form of `text` under the rules above. */
export function toTitleCase(text: string): string {
  const toks = text.split(" ");
  return toks
    .map((tok, i) => {
      if (tok === "" || tok.includes("{{") || tok.includes("<")) return tok;
      const core = trimCore(tok);
      if (core === "" || FIXED_CASING.has(core)) return tok;
      const force =
        i === 0 || i === toks.length - 1 || toks[i - 1].endsWith(":");
      if (!force && LOWER_WORDS.has(core.toLowerCase())) {
        return tok.replace(core, core.toLowerCase());
      }
      return tok
        .replace(/\p{L}/u, (c) => c.toUpperCase())
        .replace(/-(\p{L})/gu, (_, c: string) => `-${c.toUpperCase()}`);
    })
    .join(" ");
}

/** Every capitalized non-first word that is not a proper noun or fixed casing (any length). */
export function strayCapitals(text: string): string[] {
  return text
    .split(" ")
    .slice(1)
    .map(trimCore)
    .filter(
      (w) =>
        /^\p{Lu}/u.test(w) &&
        !/^\p{Lu}+$/u.test(w) &&
        !FIXED_CASING.has(w) &&
        !PROPER_NOUNS.has(w),
    );
}

/** Capitalized non-first words of 4+ letters that are not proper nouns or fixed casing. */
export function titleCaseishWords(text: string): string[] {
  const toks = text.split(" ").slice(1);
  return toks
    .map(trimCore)
    .filter(
      (w) =>
        w.length >= 4 &&
        /^\p{Lu}/u.test(w) &&
        !/^\p{Lu}+$/u.test(w) &&
        !FIXED_CASING.has(w) &&
        !PROPER_NOUNS.has(w),
    );
}

function groupRows(flat: Record<string, string>, groupKey: string): string[] {
  const dot = groupKey.lastIndexOf(".");
  const parent = dot < 0 ? "" : groupKey.slice(0, dot);
  const rows: string[] = [];
  for (const k of Object.keys(flat)) {
    if (k === groupKey) continue;
    const rel = parent
      ? k.startsWith(`${parent}.`)
        ? k.slice(parent.length + 1)
        : null
      : k;
    if (rel === null) continue;
    const parts = rel.split(".");
    const direct = parts.length === 1;
    const childRow =
      parts.length === 2 && (parts[1] === "title" || parts[1] === "label");
    if (!direct && !childRow) continue;
    if (GROUP_KEY_PATTERNS.some((r) => r.test(k))) continue;
    rows.push(k);
  }
  return rows.filter(
    (k) => classify(k, new Set()) === "title" || SWITCH_KEYS.has(k),
  );
}

/**
 * Copy never speaks to the reader or as the app: no "you", "your", "I",
 * "my", "we" or "our". Quoted text and sample speech are exempt.
 */
const PERSON_WORDS =
  /\b(you|your|you're|you'll|you've|you'd|yours|yourself|I|I'm|I'll|I've|I'd|my|me|mine|myself|we|we're|we'll|we've|our|ours|us)\b/i;

/** Sample speech or chat shown as an example, not words addressed to anyone. */
const SAMPLE_SPEECH_KEYS = new Set([
  "onboarding.demo.chat",
  "settings.dictionary.patterns.tryPlaceholder",
]);

export function personWord(text: string): string | null {
  const unquoted = text.replace(/[’]/g, "'").replace(/[“"][^”"]*[”"]/g, "");
  return unquoted.match(PERSON_WORDS)?.[0] ?? null;
}

const norm = (s: string) => s.trim().toLowerCase();

export function checkCopy(
  data: Record<string, unknown>,
  proseKeys: Set<string>,
): Failure[] {
  const flat = flatten(data);
  const fails: Failure[] = [];
  const add = (key: string, problem: string, fix: string) =>
    fails.push({ key, text: flat[key], problem, fix });

  for (const [key, text] of Object.entries(flat)) {
    const kind = classify(key, proseKeys);
    const person = SAMPLE_SPEECH_KEYS.has(key) ? null : personWord(text);
    if (person) {
      add(
        key,
        `copy addresses the reader or speaks as the app ("${person}")`,
        'rewrite in neutral, impersonal terms: "the shortcut", "the Dictionary", passive voice',
      );
    }
    if (kind === null) {
      add(
        key,
        "not classified as Title Case or sentence case",
        "match a pattern in scripts/copy-check.ts (TITLE_KEYS or SENTENCE_PATTERNS) or add the key to scripts/copy-prose-keys.txt",
      );
    } else if (kind === "title") {
      const want = toTitleCase(text);
      if (want !== text) {
        add(key, "control text must be Title Case", `change to "${want}"`);
      }
    } else if (kind === "sentence") {
      if (SWITCH_KEYS.has(key)) {
        const stray = strayCapitals(text);
        if (stray.length > 0) {
          add(
            key,
            `switch label must be sentence case, ${stray.join(", ")} capitalized`,
            "lowercase everything except the first word and proper nouns",
          );
        }
      }
      const loud = titleCaseishWords(text);
      if (loud.length >= 3) {
        add(
          key,
          `sentence case expected, ${loud.length} words are capitalized (${loud.join(", ")})`,
          "lowercase everything except the first word and proper nouns",
        );
      }
    }

    if (!DRAFT_EXEMPT_KEYS.has(key)) {
      const dbl = text.match(/\b(\p{L}+)\s+\1\b/iu);
      if (dbl) {
        add(key, `doubled word "${dbl[0]}"`, "remove the repeated word");
      }
      if (/\s$/.test(text)) {
        add(key, "trailing space", "remove the trailing space");
      }
    }
    if (/\b(TODO|TBD|lorem)\b/i.test(text)) {
      add(key, "draft marker (TODO, TBD or lorem)", "write the final copy");
    }
    if (kind === "title" && /\be\.g\./i.test(text)) {
      add(key, 'title contains "e.g."', "move the example into a hint");
    }
  }

  // A group heading must not repeat a row label inside that group.
  for (const [key, text] of Object.entries(flat)) {
    if (!GROUP_KEY_PATTERNS.some((r) => r.test(key))) continue;
    for (const row of groupRows(flat, key)) {
      if (norm(flat[row]) === norm(text)) {
        add(
          key,
          `group heading repeats the row label "${flat[row]}" (${row})`,
          "give the group a different name from its rows",
        );
      }
    }
  }
  return fails;
}
