import { createHash } from 'node:crypto';
export interface CandidateSource { file: string; text: string }
export interface CandidateReceipt { status: string; capturedAt: number; hashes: Record<string, string> }
export const sourceHash = (text: string): string => createHash('sha256').update(text, 'utf8').digest('hex');
/** Capture only controller-owned artifacts before exposing review/apply controls. */
export function candidateReceipt(status: string, sources: CandidateSource[]): CandidateReceipt {
  return { status, capturedAt: Date.now(), hashes: Object.fromEntries(sources.map(s => [s.file, sourceHash(s.text)])) };
}
/** Old/imported candidates have no authenticated receipt and stay uncertified. */
export function checkCandidateReceipt(receipt: CandidateReceipt | undefined, sources: CandidateSource[]): boolean {
  if (!receipt) return false;
  if (Object.keys(receipt.hashes).length !== sources.length || sources.some(s => !Object.hasOwn(receipt.hashes, s.file) || receipt.hashes[s.file] !== sourceHash(s.text))) throw new Error('Candidate changed after capture. Its previous verification status no longer applies. Reverify the modified source before applying it.');
  return receipt.status === 'verified';
}
export function reviewDocumentName(file: string): string { return `${file.replaceAll('/', '_')}.txt`; }
