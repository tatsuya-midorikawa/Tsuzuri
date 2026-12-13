// Language-aware SLOC (Source Lines of Code) counter for `benchmarks/algorithm`.
// Separates physical lines, blank lines, comment-only lines (including block comments and Python
// standalone docstrings), and executable SLOC, without counting comment delimiters inside strings.
import { readFileSync } from "node:fs";

export function countSourceText(text, syntax) {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  if (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();

  let blank = 0;
  let comment = 0;
  let sloc = 0;

  if (syntax === "python") {
    let inTriple = null;
    for (const rawLine of lines) {
      const trimmed = rawLine.trim();
      if (inTriple) {
        comment++;
        const closeAt = trimmed.indexOf(inTriple);
        if (closeAt >= 0) {
          const rest = trimmed.slice(closeAt + 3).trim();
          inTriple = null;
          if (rest.length > 0 && !rest.startsWith("#")) {
            comment--;
            sloc++;
          }
        }
        continue;
      }
      if (trimmed.length === 0) {
        blank++;
        continue;
      }
      if (trimmed.startsWith("#")) {
        comment++;
        continue;
      }
      if (trimmed.startsWith('"""') || trimmed.startsWith("'''")) {
        const delim = trimmed.slice(0, 3);
        const closeAt = trimmed.indexOf(delim, 3);
        if (closeAt >= 0) {
          const rest = trimmed.slice(closeAt + 3).trim();
          if (rest.length === 0 || rest.startsWith("#")) {
            comment++;
            continue;
          }
        } else {
          inTriple = delim;
          comment++;
          continue;
        }
      }
      sloc++;
    }
    return { physical: lines.length, blank, comment, sloc };
  }

  const hasBlockComments = syntax !== "zig";
  let inBlockComment = false;

  for (const rawLine of lines) {
    if (!inBlockComment && rawLine.trim().length === 0) {
      blank++;
      continue;
    }
    let hasCode = false;
    let sawComment = inBlockComment;
    let i = 0;
    const n = rawLine.length;

    while (i < n) {
      if (inBlockComment) {
        const end = rawLine.indexOf("*/", i);
        if (end < 0) {
          i = n;
          break;
        }
        inBlockComment = false;
        i = end + 2;
        continue;
      }
      const ch = rawLine[i];
      if (ch === " " || ch === "\t") {
        i++;
        continue;
      }
      if (ch === "/" && i + 1 < n && rawLine[i + 1] === "/") {
        sawComment = true;
        break;
      }
      if (hasBlockComments && ch === "/" && i + 1 < n && rawLine[i + 1] === "*") {
        sawComment = true;
        inBlockComment = true;
        i += 2;
        continue;
      }
      hasCode = true;
      if (ch === '"' || ch === "'" || (syntax === "javascript" && ch === "`") || (syntax === "go" && ch === "`")) {
        const quote = ch;
        i++;
        while (i < n) {
          if (rawLine[i] === "\\" && quote !== "`") {
            i += 2;
            continue;
          }
          if (rawLine[i] === quote) {
            i++;
            break;
          }
          i++;
        }
        continue;
      }
      i++;
    }

    if (hasCode) sloc++;
    else if (sawComment) comment++;
    else blank++;
  }

  return { physical: lines.length, blank, comment, sloc };
}

export function countFilesSloc(files, syntax) {
  const totals = { physical: 0, blank: 0, comment: 0, sloc: 0, bytes: 0, files: files.length };
  for (const file of files) {
    const buf = readFileSync(file);
    const stats = countSourceText(buf.toString("utf8"), syntax);
    totals.physical += stats.physical;
    totals.blank += stats.blank;
    totals.comment += stats.comment;
    totals.sloc += stats.sloc;
    totals.bytes += buf.length;
  }
  return totals;
}
