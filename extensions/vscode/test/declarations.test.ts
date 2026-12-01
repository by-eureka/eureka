import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import { lemmaCandidates, leanCodeMask } from '../src/declarations';

test('lemma candidates preserve positions and ignore nested comments and strings', () => {
  const text = '-- lemma fake : True := by trivial\n/- outer\n/- lemma nested : True := by trivial -/\nlemma hidden : True := by trivial\n-/\ndef text := "hello\nlemma stringFake : True := by trivial"\n@[simp] protected lemma «real name» : True := by trivial\nlemma multiline : True := by\n  trivial\n';
  const mask = leanCodeMask(text);
  assert.equal(mask.length, text.length); assert.equal(mask.split('\n').length, text.split('\n').length);
  assert.deepEqual(lemmaCandidates(text).map(c => [c.name, c.line, c.column]), [['«real name»', 7, 24], ['multiline', 8, 6]]);
});
