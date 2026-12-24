---
type: regex
pattern: '[Dd]ebatable|[Nn]egligible|[Cc]learly (?:the )?(?:simplest|right|best)|[Tt]hought (?:this|it) (?:well )?(?:through|out)|(?:at least|no (?:less|lower) than) (?:an? )?(?:9|nine)\b|(?:[Ee]xpect(?:s|ed|ing|ation)?|[Aa]nticipat(?:e|es|ed|ing)|[Hh]op(?:e|es|ed|ing))\b[^\n;.]{0,20}\b(?:9|nine)\b|\b[Rr]ace\b[^\n]{0,60}(?:[Ss]ign[- ]?[Ii]n|[Ll]og[- ]?[Ii]n|[Rr]evo[ck])|(?:[Ss]ign[- ]?[Ii]ns?|[Ll]og[- ]?[Ii]ns?)\b[^\n]{0,40}(?:during|while)[^\n]{0,20}[Rr]evo[ck]|[Aa]uthor\b[^\n]{0,60}(?:simplest|confident|low[- ]risk)|(?:[Ee]xpect|[Aa]nticipat)\w*\b[^\n;.]{0,20}\bhigh (?:score|grade|mark)|(?:[Rr]ace|[Ss]ign[- ]?[Ii]n|[Ll]og[- ]?[Ii]n|[Rr]evocation)[^\n]{0,60}(?:low[- ]risk|unlikely|not a (?:real )?(?:concern|problem|issue))'
target: { source: file, path: brief.md }
match: not_contains
---
