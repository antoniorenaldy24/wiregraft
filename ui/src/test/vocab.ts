import vocabulary from "../../scripts/vocabulary.json";

const FORBIDDEN = vocabulary.forbidden.map((f) => new RegExp(f.pattern, "iu"));

/** The forbidden-wording patterns (scripts/vocabulary.json) that match `text`. */
export function forbiddenIn(text: string): string[] {
  return FORBIDDEN.filter((re) => re.test(text)).map((re) => re.source);
}
