// Semver ordering for release versions, with prereleases.

interface ParsedVersion {
  core: [number, number, number];
  pre: string[];
}

export const parseVersion = (version: string): ParsedVersion | null => {
  const normalized = version.trim().replace(/^v/i, "").split("+")[0];
  const match = normalized.match(
    /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/,
  );
  if (!match) return null;

  return {
    core: [Number(match[1]), Number(match[2]), Number(match[3])],
    pre: match[4] ? match[4].split(".") : [],
  };
};

const isNumeric = (part: string) => /^\d+$/.test(part);

/** Semver order: 2.0.0-beta.2 < 2.0.0-beta.10 < 2.0.0. Unparseable versions compare equal. */
export const compareVersions = (a: string, b: string) => {
  const parsedA = parseVersion(a);
  const parsedB = parseVersion(b);

  if (!parsedA || !parsedB) return 0;

  for (let index = 0; index < 3; index += 1) {
    if (parsedA.core[index] !== parsedB.core[index]) {
      return parsedA.core[index] - parsedB.core[index];
    }
  }

  const preA = parsedA.pre;
  const preB = parsedB.pre;
  if (preA.length === 0 && preB.length === 0) return 0;
  if (preA.length === 0) return 1;
  if (preB.length === 0) return -1;

  const shared = Math.min(preA.length, preB.length);
  for (let index = 0; index < shared; index += 1) {
    const partA = preA[index];
    const partB = preB[index];
    if (partA === partB) continue;
    if (isNumeric(partA) && isNumeric(partB)) {
      return Number(partA) - Number(partB);
    }
    if (isNumeric(partA)) return -1;
    if (isNumeric(partB)) return 1;
    return partA < partB ? -1 : 1;
  }

  return preA.length - preB.length;
};
