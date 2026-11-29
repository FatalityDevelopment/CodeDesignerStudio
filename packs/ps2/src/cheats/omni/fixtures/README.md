# omniconvert reference conversions

`omniconvert-reference.json` holds conversions made by omniconvert 1.1.1
([pyriell/omniconvert](https://github.com/pyriell/omniconvert)), whose Action Replay 1/2 (misfire, Pyriel), AR MAX
(Parasyte, Pyriel), GameShark 3+ (Pyriel) and code-type translation routines `../` ports. omniconvert is under the
GNU General Public License, version 2 or later (`omniconvert-COPYING`); Code Designer Studio is under version 3.

They were made by building omniconvert's own routines (32-bit, MSVC) into a small command-line driver that runs
its conversion pipeline without the window, with `srand(1)` for AR MAX code ids: a corpus of raw codes covering
every command type, encrypted into each format, then each of those converted into every other format (144 cases).
`../reference.test.ts` checks the port against all of them, apart from the two places it corrects omniconvert
(listed there).
