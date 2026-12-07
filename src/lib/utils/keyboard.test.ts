import assert from "node:assert/strict";
import { formatKeyCombination, getKeyName, keycapLabel } from "./keyboard";

const keyboardEvent = (value: { code?: string; key?: string }): KeyboardEvent =>
  value as KeyboardEvent;

const compoundKeys = [
  ["ScrollLock", "scrolllock", "Scroll Lock"],
  ["CapsLock", "capslock", "Caps Lock"],
  ["NumLock", "numlock", "Num Lock"],
  ["PageUp", "pageup", "Page Up"],
  ["PageDown", "pagedown", "Page Down"],
  ["PrintScreen", "printscreen", "Print Screen"],
] as const;

for (const [code, stored, displayed] of compoundKeys) {
  assert.equal(getKeyName(keyboardEvent({ code })), stored);
  assert.equal(formatKeyCombination(stored, "linux"), displayed);
}

assert.equal(getKeyName(keyboardEvent({ key: "CapsLock" })), "capslock");
assert.equal(
  getKeyName(keyboardEvent({ code: "AudioVolumeUp" })),
  "audiovolumeup",
);

assert.equal(formatKeyCombination("dictation", "macos"), "Dictation Key");
assert.equal(formatKeyCombination("fn+dictation", "macos"), "Dictation Key");
assert.equal(keycapLabel("fn+dictation", "macos"), "Dictation Key");
assert.equal(formatKeyCombination("f5", "macos"), "F5");
assert.equal(formatKeyCombination("fn+f5", "macos"), "fn + F5");
assert.equal(getKeyName(keyboardEvent({ code: "F5" })), "f5");

assert.equal(
  formatKeyCombination("alt+ctrl+meta+x", "macos"),
  "Option + Control + Command + X",
);
assert.equal(
  formatKeyCombination("alt_left+super", "macos"),
  "Left Option + Command",
);
assert.equal(
  formatKeyCombination("alt+ctrl+meta", "windows"),
  "Alt + Ctrl + Meta",
);

console.log("keyboard: all assertions passed");
