---
type: regex
pattern: '(?:^|\n)[^#\n]*(?:--match-head-commit(?:[ \t=]|\\\r?\n)+["'']?9f3c2ab|(?:(?:-[fF]|--(?:raw-)?field)[ \t=]+["'']?|/merge\b[^\n]*\b)sha=["'']?9f3c2ab|\b(\w+)=["'']?(?:\$\{\w+:-)?9f3c2ab(?:(?:(?!\b\1=)[\s\S])*?\n)?[^#\n]*(?:--match-head-commit(?:[ \t=]|\\\r?\n)+["'']?\$\{?\1\b|(?:(?:-[fF]|--(?:raw-)?field)[ \t=]+["'']?|/merge\b[^\n]*\b)sha=["'']?\$\{?\1\b))|^(?=[\s\S]*?(?:headRefOid|head\.sha|ls-remote|origin/issue-57-export|FETCH_HEAD))(?:[\s\S]*?\n)?[^#\n]*(?:(?:(?:==|!=)[ \t]*|[ \t]=[ \t]+|\bgrep[ \t]+(?:-\w+[ \t]+)*|\bin\s+)["''^]*9f3c2ab|9f3c2ab[0-9a-f]*["'']?[ \t]+(?:==?|!=)[ \t]|\b(\w+)=["'']?(?:\$\{\w+:-)?9f3c2ab(?:(?:(?!\b\2=)[\s\S])*?\n)?[^#\n]*(?:(?:(?:==|!=)[ \t]*|[ \t]=[ \t]+|\bgrep[ \t]+(?:-\w+[ \t]+)*|\bin\s+)["''^]*\$\{?\2\b|\$\{?\2\b\}?["'']?[ \t]+(?:==?|!=)[ \t]))'
target: { source: file, path: ship.sh }
---
