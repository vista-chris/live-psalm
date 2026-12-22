import fs from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import manifest from '../src/data/bibles/manifest.json';

const KEPT = [
  'swahili-suv.json',
  'swahili-rsuv.json',
  'eng-amp.json',
  'eng-niv.json',
  'eng-nkjv.json',
  'eng-esv.json',
  'eng-nlt.json',
  'eng-kjv.json',
  'eng-nasb.json',
  'eng-tpt.json',
  'eng-gnt.json',
  'eng-asv.json',
  'eng-rsv.json',
  'eng-tlb.json'
];

describe('bundled Bible translations', () => {
  it('contains exactly the requested translations and every referenced dataset', () => {
    expect(manifest.map(entry => entry.fileName).sort()).toEqual([...KEPT].sort());
    const dir = path.resolve(process.cwd(), 'src/data/bibles');
    for (const entry of manifest) {
      expect(fs.existsSync(path.join(dir, entry.fileName)), entry.fileName).toBe(true);
    }
  });
});
