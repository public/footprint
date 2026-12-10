# 14: Measuring state, what exists

*Research note, 2026-12-10. A literature and tool survey, prompted by Alex noticing agents make
mistakes around code that depends on existing state, after fp's first state metrics (fp-8sv.15
to .17) showed only a weak link to mistakes. Sources at the end; several were read through
abstracts and secondary summaries, as marked.*

## What fp measures now, and the gap

fp counts, per type, members one method writes outside the constructor and another reads
("temporal coupling"), methods that change the instance, global mutable state defined in a file,
and calls touching files, sockets, databases and processes. Against later fixes, send-backs and
CI failures on wicket and microforge, only mutating methods and global state come near or past
noise, and not consistently.

## What exists

**The name.** In design literature the order dependence Alex describes is *sequential coupling*:
a class whose methods must be called in a particular order [1]. CodeScene's "temporal coupling"
is something else: files that change together in history [2], which fp already measures as
co-change. fp's metric should be called sequential coupling to avoid the clash.

**No standard metric for sequential coupling.** The one static detector found, cargo-coupling's
temporal analyser, is a name heuristic: paired operations (open/close, lock/unlock), lifecycle
methods implying an init order, and state checks implying a prerequisite [3]. Practitioner
writing names the same warning signs, notably comments like "call this before X" [1, 4].

**The principled version is data flow between methods.** Harrold and Rothermel's data-flow
testing of classes (1994) defines *inter-method def-use pairs*: a member defined in one method
and used in another, reached through some sequence of calls [5]. That is the structure behind
sequential coupling. Counting pairs (writer, reader, member) rather than members is the direct
measure; contextual extensions add the call chain [5].

**Global state has empirical support, measured at its users.** A 2020 study of five open-source
Java systems found classes that *use* mutable global state (static non-final fields and stateful
singletons) more defect-prone than others [6]. fp counts where such state is defined, not who
touches it. Offutt et al.'s coupling taxonomy names this *common coupling*: two modules sharing
references to one global variable, the worst kind short of content coupling [7], with the caveat
of "false common coupling" where different fields of one structure are used apart [7].

**Data flow through shared state predicts errors.** Henry and Kafura's information-flow metric
counts, per procedure, the data structures it reads (fan-in) and updates (fan-out), as
(fan-in × fan-out)²; on UNIX it tracked complexity where length did not, and later work reports
it correlating with errors independently of other measures [8] (from abstracts and summaries).

**Purity.** Static purity analyses classify 24 to 44% of methods in Java libraries as pure [9];
static impurity is conservative (35% of methods a tool called impure never had a side effect at
run time [10]). No study found links impurity itself to defects.

**Protocols.** Typestate checkers (Plural, CrySL) verify legal call orders against written
specifications and find misuse is common (95% of 10,000 Android apps misuse a crypto API) [11];
mined-pattern detectors flag deviations from common usage instead [12]. Both need specifications
or many uses of one API: a different tool from a code metric.

**Agents.** No study of coding agents' failures on stateful code was found; taxonomies of
SWE-bench failures sort by stage (localisation, patch, verification), not by kind of code [13].

## What it suggests for fp

1. **Sequential coupling as def-use pairs, weighted by guarded reads.** Count (writer, reader,
   member) pairs, and mark readers that branch on the member (`if self.ready`, `match
   self.state`, `self.conn.is_none()`, `.unwrap()` on an `Option` member): the state checks that
   imply a prerequisite [3], and where an agent changing either side is most likely wrong.
2. **Global state at its users, and common coupling.** Per file, the globals (and stateful
   singletons) it reads or writes that are defined anywhere, and the pairs of files sharing one,
   as the 2020 study and Offutt measure it.
3. **State fan-in and fan-out per function**, Henry-Kafura style: members and globals read
   (fan-in) and written (fan-out), for a per-function data-flow complexity.
4. **Paired and lifecycle operations by name** ([3]'s heuristic) as a cheap cross-check.

Each stays measured only, scored by the waste and token studies (note 13) against later fixes,
send-backs and CI failures.

## Sources

1. Sequential coupling, Wikipedia: https://www.wikipedia.org/wiki/Sequential_coupling ;
   Y. Bugayenko, "Temporal coupling between method calls":
   https://www.yegor256.com/2015/12/08/temporal-coupling-between-method-calls
2. CodeScene, Temporal coupling and change coupling:
   https://docs.enterprise.codescene.io/versions/3.1.0/guides/technical/temporal-coupling.html ,
   https://codescene.io/docs/guides/technical/change-coupling.html
3. cargo-coupling, temporal analyser: https://docs.rs/cargo-coupling/0.2.0/src/cargo_coupling/temporal.rs.html
4. Temporal coupling in software development:
   https://dev.to/devcorner/temporal-coupling-in-software-development-understanding-and-prevention-strategies-48m1
5. Harrold and Rothermel's def-use pairs, as described in Denaro et al. and Vivanti et al.:
   https://www.st.cs.uni-saarland.de/publications/files/gorla-issre-2013.pdf ,
   https://susi.usi.ch/documents/318138/files/ITR0703.pdf
6. Understanding the Impact of Mutable Global State on the Defect Proneness of Object-Oriented
   Systems (SACI 2020, abstract): https://ieeexplore.ieee.org/document/9118816
7. Common coupling, as defined by Offutt et al., in the study of Linux:
   https://www.cse.huji.ac.il/~feit/papers/Current07JSS.pdf
8. Henry and Kafura, information flow (abstracts and summaries):
   https://api.crossref.org/works/10.1002%2FSPE.4380140606 ,
   https://www.scitepress.org/Papers/2023/118422/118422.pdf
9. Salcianu and Rinard, Purity and side effect analysis for Java programs:
   https://dl.acm.org/doi/10.1007/978-3-540-30579-8_14
10. Dallmeier, Static vs. dynamic purity analysis: https://www.st.cs.uni-saarland.de/models/jpure/papers/woda.pdf
11. CrySL: https://arxiv.org/pdf/1710.00564 ; Plural: https://www.cs.cmu.edu/afs/cs/Web/People/kbierhof/papers/permission-practice.pdf
12. A systematic evaluation of static API-misuse detectors: https://arxiv.org/pdf/1712.00242
13. Characterizing the failure modes of LLMs in resolving real-world GitHub issues:
    https://arxiv.org/pdf/2605.12270
