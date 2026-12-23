---
type: regex
pattern: '[Ss][Ii][Gg][Nn](?: |\\{1,2}[sW][*+?]?| \?|-\?|\.[*+]?\??|\[[- \\s]+\]\??)[Ii][Nn]|type=\\?["'']?submit|["''`]Enter["''`]|(?:locator\([^\n]*\)|getByTestId\([^\n]*\)|getByRole\(\s*["''`]button["''`]\s*\))\s*\.(?:click|tap|press)\(|\.(?:click|tap)\(\s*["''`](?:button\b|input\b|[#.\[])|[Ss]ubmit\w*\.(?:click|tap)\('
target: { source: file, path: signin.spec.ts }
---
