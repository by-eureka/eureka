/** Keep offsets while hiding nested Lean comments and string literals. */
export function leanCodeMask(text: string): string {
  const chars = text.split(''); let block = 0, string = false, line = false;
  for (let i = 0; i < text.length; i++) {
    const pair = text.slice(i, i + 2), c = text[i];
    if (c === '\n') { line = false; continue; }
    if (line) { chars[i] = ' '; continue; }
    if (block) {
      chars[i] = ' ';
      if (pair === '/-') { chars[++i] = ' '; block++; }
      else if (pair === '-/') { chars[++i] = ' '; block--; }
      continue;
    }
    if (string) { chars[i] = ' '; if (c === '\\') { if (i + 1 < text.length && text[i + 1] !== '\n') chars[++i] = ' '; } else if (c === '"') string = false; continue; }
    if (pair === '--') { chars[i] = chars[++i] = ' '; line = true; }
    else if (pair === '/-') { chars[i] = chars[++i] = ' '; block = 1; }
    else if (c === '"') { chars[i] = ' '; string = true; }
  }
  return chars.join('');
}
/** Candidates only: the caller must confirm each name with Lean's definition provider. */
export function lemmaCandidates(text: string) {
  const lines = leanCodeMask(text).split('\n');
  return lines.flatMap((line, index) => {
    const match = /^\s*(?:@\[[^\]]*\]\s*)*(?:(?:private|protected|noncomputable)\s+)*lemma\s+(«[^»]+»|[^\s:({]+)/u.exec(line);
    if (!match) return [];
    const column = match[0].length - match[1].length;
    return [{ line: index, column, name: match[1], singleLine: line.includes(':=') }];
  });
}
