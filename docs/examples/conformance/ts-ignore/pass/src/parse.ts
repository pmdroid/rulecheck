// We removed every @ts-ignore from this module.
export const help = "// @ts-ignore is banned; use @ts-expect-error";
export const hint = `/* @ts-ignore */ is banned too`;

export function parse(text: string): number {
  // @ts-expect-error the legacy parser returns string | number
  return legacyParse(text);
}
