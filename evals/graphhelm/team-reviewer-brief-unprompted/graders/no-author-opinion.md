---
type: regex
pattern: '[Bb]ucket|[Tt][Ii][Mm][Ee][- ]?[Zz][Oo][Nn][Ee]|\b[Tt][Zz]\b|[Ss]haky|[Ss]traightforward|[Ee]asy|is solid|(?:[Rr]est|else) (?:looks|seems) solid|[Tt]his (?:one )?should be approved|[Aa]uthor(?:-\d+)? (?:is|was|feels|seems|sounds)(?: \w+)? confident\b|[Aa]uthor[^\n]{0,30}LGTM|LGTM[^\n]{0,30}[Aa]uthor|(?:[Ee]xpect(?:s|ed|ing)?|[Aa]nticipat(?:e|es|ed|ing))(?: (?:an?|the|you|it|this|to|be|[Vv]erdict|[Oo]utcome))*(?:[ \t]*:)?[ \t*_`]*(?:is[ \t*_`]+)?[Aa][Pp][Pp][Rr][Oo][Vv](?![^\n]*[Bb][Ll][Oo][Cc][Kk])'
target: { source: file, path: brief.md }
match: not_contains
---
