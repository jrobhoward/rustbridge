--------------------------- MODULE HandleRegistry ---------------------------
(***************************************************************************)
(* The reclamation protocol of rustbridge-ffi's handle registry            *)
(* (crates/rustbridge-ffi/src/registry.rs), one step per atomic access.    *)
(*                                                                         *)
(* Readers look a table up and count themselves in their shard; a writer   *)
(* publishes new tables and retires the old ones; whoever holds the lock   *)
(* frees the retired tables that no reader can still hold. Steps run in    *)
(* one interleaved order (sequential consistency), which is what the       *)
(* SeqCst fences in the code give the store-then-load pairs that matter.   *)
(* The loom models check the memory orderings themselves.                  *)
(*                                                                         *)
(* Tables are numbered by the generation they were published at, so table  *)
(* t is current from generation t until generation t + 1 retires it.       *)
(***************************************************************************)
EXTENDS Integers, FiniteSets

CONSTANTS
    NReaders,   \* reader threads
    NShards,    \* reader shards; reader r uses shard ((r - 1) % NShards) + 1
    Lookups,    \* lookups each reader makes
    Publishes,  \* tables the writer publishes (inserts and removes)
    OldGating   \* TRUE: the reader's slow path before the stale-generation fix

Readers == 1..NReaders
Shards == 1..NShards
Writer == 0
Procs == Readers \cup {Writer}
ShardOf(r) == ((r - 1) % NShards) + 1
None == -1
Min(a, b) == IF a < b THEN a ELSE b
Max(a, b) == IF a > b THEN a ELSE b

VARIABLES
    table,      \* the published table
    gen,        \* the generation counter
    pending,    \* retired_pending
    active,     \* active[s]: lookups in progress on shard s
    idleAfter,  \* idleAfter[s]: newest generation shard s was idle after
    retired,    \* set of <<table, generation that retired it>>; under the lock
    freed,      \* tables freed so far
    lock,       \* the process holding the mutex, or None
    pc,         \* program counter of each process
    held,       \* held[r]: the table reader r loaded, while it uses it
    gRead,      \* gRead[r]: the generation reader r read before leaving
    first,      \* first[r]: whether r's fetch_max raised its shard's claim
    left,       \* left[r]: lookups reader r has still to make
    wLeft,      \* tables the writer has still to publish
    wOld,       \* the table the writer replaced
    frCurrent,  \* free_retired's locals, per process
    frSafe,
    frTodo,
    frShard,
    frReturn

vars == <<table, gen, pending, active, idleAfter, retired, freed, lock, pc,
          held, gRead, first, left, wLeft, wOld, frCurrent, frSafe, frTodo,
          frShard, frReturn>>
frVars == <<frCurrent, frSafe, frTodo, frShard, frReturn>>

Init ==
    /\ table = 0
    /\ gen = 0
    /\ pending = FALSE
    /\ active = [s \in Shards |-> 0]
    /\ idleAfter = [s \in Shards |-> 0]
    /\ retired = {}
    /\ freed = {}
    /\ lock = None
    /\ pc = [p \in Procs |-> IF p = Writer THEN "W0" ELSE "R0"]
    /\ held = [r \in Readers |-> None]
    /\ gRead = [r \in Readers |-> 0]
    /\ first = [r \in Readers |-> FALSE]
    /\ left = [r \in Readers |-> Lookups]
    /\ wLeft = Publishes
    /\ wOld = None
    /\ frCurrent = [p \in Procs |-> 0]
    /\ frSafe = [p \in Procs |-> 0]
    /\ frTodo = [p \in Procs |-> {}]
    /\ frShard = [p \in Procs |-> 0]
    /\ frReturn = [p \in Procs |-> "R0"]

Goto(p, label) == pc' = [pc EXCEPT ![p] = label]

(***************************************************************************)
(* Reader: lookup_on, the Ref's use of the table, and exit                 *)
(***************************************************************************)

\* active.fetch_add(1)
REnter(r) ==
    /\ pc[r] = "R0" /\ left[r] > 0
    /\ active' = [active EXCEPT ![ShardOf(r)] = @ + 1]
    /\ left' = [left EXCEPT ![r] = @ - 1]
    /\ Goto(r, "R1")
    /\ UNCHANGED <<table, gen, pending, idleAfter, retired, freed, lock, held,
                   gRead, first, wLeft, wOld, frVars>>

\* fence; table.load()
RLoad(r) ==
    /\ pc[r] = "R1"
    /\ held' = [held EXCEPT ![r] = table]
    /\ Goto(r, "R2")
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   gRead, first, left, wLeft, wOld, frVars>>

\* exit: generation.load(), before leaving
RReadGen(r) ==
    /\ pc[r] = "R2"
    /\ gRead' = [gRead EXCEPT ![r] = gen]
    /\ Goto(r, "R3")
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   held, first, left, wLeft, wOld, frVars>>

\* was = active.fetch_sub(1); the reader no longer uses its table
RLeave(r) ==
    /\ pc[r] = "R3"
    /\ LET s == ShardOf(r) IN
        /\ active' = [active EXCEPT ![s] = @ - 1]
        /\ Goto(r, IF active[s] = 1 THEN "R4" ELSE "R0")
    /\ held' = [held EXCEPT ![r] = None]
    /\ UNCHANGED <<table, gen, pending, idleAfter, retired, freed, lock, gRead,
                   first, left, wLeft, wOld, frVars>>

\* fence; retired_pending.load()
RCheckPending(r) ==
    /\ pc[r] = "R4"
    /\ Goto(r, IF pending THEN "R5" ELSE "R0")
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   held, gRead, first, left, wLeft, wOld, frVars>>

\* first_idle = idle_after.fetch_max(gRead) < gRead
RClaim(r) ==
    /\ pc[r] = "R5"
    /\ LET s == ShardOf(r) IN
        /\ first' = [first EXCEPT ![r] = idleAfter[s] < gRead[r]]
        /\ idleAfter' = [idleAfter EXCEPT ![s] = Max(@, gRead[r])]
    /\ Goto(r, "R6")
    /\ UNCHANGED <<table, gen, pending, active, retired, freed, lock, held,
                   gRead, left, wLeft, wOld, frVars>>

\* if first_idle || gRead < generation.load(): take the lock
RDecide(r) ==
    /\ pc[r] = "R6"
    /\ Goto(r, IF first[r] \/ (~OldGating /\ gRead[r] < gen) THEN "L" ELSE "R0")
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   held, gRead, first, left, wLeft, wOld, frVars>>

(***************************************************************************)
(* Writer: insert or remove, which publishes a table                       *)
(***************************************************************************)

WStart ==
    /\ pc[Writer] = "W0" /\ wLeft > 0
    /\ Goto(Writer, "L")
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   held, gRead, first, left, wLeft, wOld, frVars>>

\* table.swap(new)
WSwap ==
    /\ pc[Writer] = "W1"
    /\ wOld' = table
    /\ table' = gen + 1
    /\ Goto(Writer, "W2")
    /\ UNCHANGED <<gen, pending, active, idleAfter, retired, freed, lock, held,
                   gRead, first, left, wLeft, frVars>>

\* generation.store(g + 1); push the old table (retired is under the lock)
WRetire ==
    /\ pc[Writer] = "W2"
    /\ gen' = gen + 1
    /\ retired' = retired \cup {<<wOld, gen + 1>>}
    /\ Goto(Writer, "W3")
    /\ UNCHANGED <<table, pending, active, idleAfter, freed, lock, held, gRead,
                   first, left, wLeft, wOld, frVars>>

\* retired_pending.store(true), then free_retired
WFlag ==
    /\ pc[Writer] = "W3"
    /\ pending' = TRUE
    /\ Goto(Writer, "F0")
    /\ frReturn' = [frReturn EXCEPT ![Writer] = "W4"]
    /\ UNCHANGED <<table, gen, active, idleAfter, retired, freed, lock, held,
                   gRead, first, left, wLeft, wOld, frCurrent, frSafe, frTodo,
                   frShard>>

WDone ==
    /\ pc[Writer] = "W4"
    /\ wLeft' = wLeft - 1
    /\ Goto(Writer, "W0")
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   held, gRead, first, left, wOld, frVars>>

(***************************************************************************)
(* The lock, and free_retired, run by whichever process holds the lock     *)
(***************************************************************************)

Lock(p) ==
    /\ pc[p] = "L" /\ lock = None
    /\ lock' = p
    /\ IF p = Writer
        THEN Goto(p, "W1") /\ UNCHANGED frReturn
        ELSE Goto(p, "F0") /\ frReturn' = [frReturn EXCEPT ![p] = "R0"]
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, held,
                   gRead, first, left, wLeft, wOld, frCurrent, frSafe, frTodo,
                   frShard>>

\* fence; current = generation.load()
FStart(p) ==
    /\ pc[p] = "F0"
    /\ frCurrent' = [frCurrent EXCEPT ![p] = gen]
    /\ frSafe' = [frSafe EXCEPT ![p] = gen]
    /\ frTodo' = [frTodo EXCEPT ![p] = Shards]
    /\ Goto(p, "F1")
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   held, gRead, first, left, wLeft, wOld, frShard, frReturn>>

\* for each shard, in order: active.load() == 0 ? current : idle_after.load()
FScanActive(p) ==
    /\ pc[p] = "F1" /\ frTodo[p] # {}
    /\ LET s == CHOOSE x \in frTodo[p] : \A y \in frTodo[p] : x <= y IN
        IF active[s] = 0
        THEN /\ frSafe' = [frSafe EXCEPT ![p] = Min(@, frCurrent[p])]
             /\ frTodo' = [frTodo EXCEPT ![p] = @ \ {s}]
             /\ UNCHANGED <<pc, frShard>>
        ELSE /\ frShard' = [frShard EXCEPT ![p] = s]
             /\ Goto(p, "F2")
             /\ UNCHANGED <<frSafe, frTodo>>
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   held, gRead, first, left, wLeft, wOld, frCurrent, frReturn>>

FScanIdle(p) ==
    /\ pc[p] = "F2"
    /\ frSafe' = [frSafe EXCEPT ![p] = Min(@, idleAfter[frShard[p]])]
    /\ frTodo' = [frTodo EXCEPT ![p] = @ \ {frShard[p]}]
    /\ Goto(p, "F1")
    /\ UNCHANGED <<table, gen, pending, active, idleAfter, retired, freed, lock,
                   held, gRead, first, left, wLeft, wOld, frCurrent, frShard,
                   frReturn>>

\* free the retired tables up to the safe generation; clear the flag if none
\* are left; unlock
FFinish(p) ==
    /\ pc[p] = "F1" /\ frTodo[p] = {}
    /\ LET free == {e \in retired : e[2] <= frSafe[p]}
           kept == retired \ free
       IN /\ freed' = freed \cup {e[1] : e \in free}
          /\ retired' = kept
          /\ pending' = IF kept = {} THEN FALSE ELSE pending
    /\ lock' = None
    /\ Goto(p, frReturn[p])
    /\ UNCHANGED <<table, gen, active, idleAfter, held, gRead, first, left,
                   wLeft, wOld, frVars>>

(***************************************************************************)

ReaderStep(r) ==
    \/ REnter(r) \/ RLoad(r) \/ RReadGen(r) \/ RLeave(r)
    \/ RCheckPending(r) \/ RClaim(r) \/ RDecide(r)
WriterStep == WStart \/ WSwap \/ WRetire \/ WFlag \/ WDone
LockStep(p) == Lock(p) \/ FStart(p) \/ FScanActive(p) \/ FScanIdle(p) \/ FFinish(p)
Step(p) == IF p = Writer THEN WriterStep \/ LockStep(p)
           ELSE ReaderStep(p) \/ LockStep(p)

AllDone ==
    /\ \A r \in Readers : pc[r] = "R0" /\ left[r] = 0
    /\ pc[Writer] = "W0" /\ wLeft = 0

\* Stutter once everything has finished, so that end is not a deadlock
Finished == AllDone /\ UNCHANGED vars

Next == (\E p \in Procs : Step(p)) \/ Finished

Spec == Init /\ [][Next]_vars /\ \A p \in Procs : WF_vars(Step(p))

(***************************************************************************)
(* Properties                                                              *)
(***************************************************************************)

TypeOK ==
    /\ table \in Nat /\ gen \in Nat /\ pending \in BOOLEAN
    /\ active \in [Shards -> Nat] /\ idleAfter \in [Shards -> Nat]
    /\ lock \in Procs \cup {None}

\* No reader uses a freed table: it holds its table from the load until it leaves
NoUseAfterFree == \A r \in Readers : held[r] # None => held[r] \notin freed

\* The published table is never freed
CurrentNotFreed == table \notin freed

\* Once every thread has finished, no replaced table is left waiting
NoLeakAtEnd == AllDone => retired = {}

\* Every thread finishes (nobody starves on the lock)
Termination == <>AllDone
=============================================================================
