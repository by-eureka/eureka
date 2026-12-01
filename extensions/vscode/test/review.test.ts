import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import { reviewDiff, reviewStatus, unchangedSinceReview, ReviewFile } from '../src/review';
test('review previews count changes and collapse unchanged context', () => {
  const before = Array.from({ length: 80 }, (_, i) => `line ${i}`).join('\n') + '\n';
  const after = before.replace('line 40\n', 'proof accepted\nextra line\n');
  const diff = reviewDiff(before, after);
  assert.equal(diff.added, 2); assert.equal(diff.removed, 1); assert.ok(diff.rows.length < 20); assert.ok(diff.rows.some(r => r.kind === 'gap' && r.omitted! > 0));
});
test('reviews distinguish conflicts, unsaved old applies, accepted files and newer edits', () => {
  assert.equal(reviewStatus('original', 'candidate', 'original'), 'pending');
  assert.equal(reviewStatus('newer edits', 'candidate', 'original'), 'conflict');
  assert.equal(reviewStatus('candidate', 'candidate', 'original', true), 'unsaved');
  assert.equal(reviewStatus('candidate', 'candidate', 'original', false), 'accepted');
  assert.equal(reviewStatus('same', 'same', 'same'), 'unchanged');
  assert.equal(unchangedSinceReview('newer edits', { before: 'original' } as ReviewFile), false);
});
test('unusually large diff previews remain bounded and never mutate the proposal', () => {
  const before = 'x'.repeat(20000), after = 'y'.repeat(20000), result = reviewDiff(before, after);
  assert.ok(result.truncated); assert.ok(result.rows.length <= 800); assert.ok(result.rows.every(r => r.text.length <= 2000)); assert.equal(after.length, 20000);
});
