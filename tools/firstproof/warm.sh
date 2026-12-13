#!/usr/bin/env bash
# Fetch dependencies for these fixed trusted templates only.
set -euo pipefail
dir=$(mktemp -d)
trap 'rm -r -- "$dir"' EXIT
cd "$dir"
for class in article amsart; do
    for size in 10 11 12; do
        printf '\\documentclass[%spt]{%s}\n' "$size" "$class" >sample.tex
        cat >>sample.tex <<'TEX'
\usepackage{amsmath,amsthm,amssymb,geometry,mathtools,mathrsfs,bm}
\usepackage{booktabs,enumitem,microtype,xcolor,hyperref}
\title{Test $3\times4$}
\newtheorem{lemma}{Lemma}
\begin{document}\maketitle
\begin{abstract}Test\end{abstract}
\section{Test}
\begin{lemma}$\mathscr X\bm x\boldsymbol a\sum\limits_{i=0}^m 1 \ne \varnothing$
$\begin{pmatrix}1&2\\3&4\end{pmatrix}$\end{lemma}
\begin{proof}Test\end{proof}
\newcommand{\probe}{\texttt{test}\emph{test}\textsc{test}\textsf{test}
\textbf{test}$a^3_4 \mathbb R \times \square \sum^n_i \frac{1}{2}$}
{\scriptsize\probe}{\footnotesize\probe}{\small\probe}
{\normalsize\probe}{\large\probe}{\Large\probe}
\end{document}
TEX
        tectonic --untrusted sample.tex
    done
done
for package in algorithmic algpseudocode; do
    printf '\\documentclass{article}\n\\usepackage{algorithm,parskip,fullpage,%s}\n' "$package" >sample.tex
    printf '\\begin{document}Test\\end{document}\n' >>sample.tex
    tectonic --untrusted sample.tex
done
