#!/usr/bin/env python3
"""Make src/services/emoji/data.tsv from Unicode's own files.

python3 tools/emoji_data.py DIR > src/services/emoji/data.tsv

DIR holds emoji-test.txt (unicode.org/Public/emoji/latest) and, from
unicode-org/cldr-json, ann-LANG.json (cldr-annotations-full) and
der-LANG.json (cldr-annotations-derived-full) for en, es and es-MX.

A line per emoji: emoji, group digit, version, English name, Spanish name,
what the search looks at (folded `english name|spanish name|keyword|...`)
and where a skin tone goes (`0`, `0,3`: after those characters, in place of
a following U+FE0F; `-` = nowhere).
"""
import json
import re
import sys
import unicodedata

GROUPS = [
    "Smileys & Emotion", "People & Body", "Animals & Nature", "Food & Drink",
    "Travel & Places", "Activities", "Objects", "Symbols", "Flags",
]
TONES = range(0x1F3FB, 0x1F400)
VS16 = "\ufe0f"


def notes(folder, lang):
    out = {}
    for kind, key in (("der", "annotationsDerived"), ("ann", "annotations")):
        with open(f"{folder}/{kind}-{lang}.json") as f:
            out.update(json.load(f)[key]["annotations"])
    return out


def fold(s):
    s = unicodedata.normalize("NFD", s.lower())
    return "".join(c for c in s if not unicodedata.combining(c)).replace("|", " ").replace("’", "'").strip()


def with_tone(chars, places, tone):
    out = []
    for i, c in enumerate(chars):
        if c == VS16 and i - 1 in places:
            continue
        out.append(c)
        if i in places:
            out.append(tone)
    return "".join(out)


def main(folder):
    lines = re.findall(
        r"^# group: (.*)$|^([0-9A-F ]+?) +; fully-qualified +# \S+ E([\d.]+) (.*)$",
        open(f"{folder}/emoji-test.txt").read(), re.M)
    group, plain, toned, bases = None, [], set(), set()
    for g, codes, version, name in lines:
        if g:
            group = g
            continue
        chars = [chr(int(c, 16)) for c in codes.split()]
        if any(ord(c) in TONES for c in chars):
            toned.add("".join(chars))
            bases.update(chars[i - 1] for i, c in enumerate(chars) if i and ord(c) in TONES)
        elif group in GROUPS:
            plain.append(("".join(chars), GROUPS.index(group), version, name))
    en, es, mx = (notes(folder, lang) for lang in ("en", "es", "es-MX"))
    for emoji, group, version, name in plain:
        bare = emoji.replace(VS16, "")
        look = lambda d: d.get(emoji) or d.get(bare) or {}
        e, s, m = look(en), look(es), look(mx)
        first = lambda *d: next((x["tts"][0] for x in d if x.get("tts")), None)
        english = first(e) or name
        spanish = first(m, s) or english
        words = [fold(english), fold(spanish)]
        for w in [name, first(s) or ""] + [k for x in (e, m, s) for k in x.get("default", [])]:
            w = fold(w)
            # A keyword that is already a word of what is there adds nothing.
            if w and not any(re.search(rf"(^|[ |]){re.escape(w)}($|[ |])", x) for x in words):
                words.append(w)
        chars = list(emoji)
        places = [i for i, c in enumerate(chars) if c in bases]
        ok = places and all(with_tone(chars, places, chr(t)) in toned for t in TONES)
        print("\t".join([emoji, str(group), version, english, spanish, "|".join(words),
                         ",".join(map(str, places)) if ok else "-"]))


main(sys.argv[1])
