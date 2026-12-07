"""Plain English text normalizer for scoring.

Both the reference and the hypothesis go through the same steps, so the scores
compare words, not formatting:

  1. Unicode NFKC, then curly apostrophes become straight ones.
  2. Lowercase.
  3. Common English contractions expand ("won't" -> "will not", "we're" ->
     "we are", via jiwer's ExpandCommonEnglishContractions).
  4. Whole numbers written as digits become words ("1,250" -> "one thousand two
     hundred fifty", "20%" -> "twenty percent"), so a model that writes digits
     and a reference that spells them out agree. Anything over 999,999,999 is left as digits; a decimal point or currency
     symbol is just punctuation (step 5), so "3.5" scores as "3 5".
  5. Punctuation and symbols become spaces, except an apostrophe between
     letters ("o'clock", "john's").
  6. Whitespace collapses to single spaces.

It does not fold spelling variants (colour/color), expand abbreviations, or
drop filler words. Scores are comparable only with themselves: a baseline made
with one version of this file is not comparable with another.
"""

from __future__ import annotations

import re
import unicodedata

import jiwer

_CONTRACTIONS = jiwer.ExpandCommonEnglishContractions()
_NUMBER = re.compile(r"(?<![\w.,])(\d{1,3}(?:,\d{3})+|\d+)(%?)(?![\w]|[.,]\d)")
_KEEP = re.compile(r"[^\w\s']|_")
_STRAY_APOSTROPHE = re.compile(r"(?<![^\W\d_])'|'(?![^\W\d_])")

_ONES = (
    "zero one two three four five six seven eight nine ten eleven twelve thirteen "
    "fourteen fifteen sixteen seventeen eighteen nineteen"
).split()
_TENS = "_ _ twenty thirty forty fifty sixty seventy eighty ninety".split()


def _below_thousand(n: int) -> list[str]:
    words: list[str] = []
    if n >= 100:
        words += [_ONES[n // 100], "hundred"]
        n %= 100
    if n >= 20:
        words.append(_TENS[n // 10])
        n %= 10
        if n:
            words.append(_ONES[n])
    elif n or not words:
        words.append(_ONES[n])
    return words


def number_to_words(n: int) -> str:
    """Words for 0 <= n < 1,000,000,000, spoken the usual way ("one hundred five")."""
    if n == 0:
        return "zero"
    words: list[str] = []
    for size, name in ((1_000_000, "million"), (1_000, "thousand"), (1, "")):
        chunk, n = divmod(n, size)
        if chunk:
            words += _below_thousand(chunk)
            if name:
                words.append(name)
    return " ".join(words)


def _spell_number(match: re.Match[str]) -> str:
    value = int(match.group(1).replace(",", ""))
    if value >= 1_000_000_000:
        return match.group(0)
    return " " + number_to_words(value) + (" percent " if match.group(2) else " ")


def normalize(text: str) -> str:
    text = unicodedata.normalize("NFKC", text)
    text = text.replace("‘", "'").replace("’", "'").replace("ʼ", "'")
    text = text.lower()
    text = _CONTRACTIONS(text)
    text = _NUMBER.sub(_spell_number, text)
    text = _KEEP.sub(" ", text)
    text = _STRAY_APOSTROPHE.sub(" ", text)
    return " ".join(text.split())
