# Commuting idempotents

Let f and g be endomaps of an arbitrary set. An endomap h is idempotent when
h(h(x)) = h(x) for every x. Two endomaps commute when f(g(x)) = g(f(x)) for every x.

If f and g are idempotent and commute, their composition is idempotent.
To see this, move the middle g past f, then use each idempotence law once.

If f(g(x)) = x and f is idempotent, then f(x) = x. This implication needs
neither idempotence of g nor commutativity. Apply f to the equality.

Consequently, for commuting idempotents the fixed points of their composition
are exactly the common fixed points. Use the previous implication in both
orders. The converse follows by substitution.

For any endomap, applying the identity function before it has no effect.
A classification of noncommuting idempotents is outside this note.
