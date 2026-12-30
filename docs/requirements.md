# midi-format: Requirements

What the crate has to achieve. The [specification](specification.md) says how each requirement is met. What the standard says is in the [inventory](research/standard/README.md), what is wrong in real files in the [catalogue of faults](research/faults.md).

1. **The complete standard,** 1.0 and 2.x, as far as it is published: files and live messages. The connection to a device is not part of it.
2. **No input can crash it:** no panic, no `unsafe`, no endless loop, bounded memory.
3. **Reading takes what is there.** Where programs do a thing in different ways, the reader recognises which way was used and gives the data in one correct form. Where it cannot be recognised for certain, the reader takes the most likely way, says that it is a guess, and keeps the original bytes, so that nothing is lost and the caller can choose otherwise. Every fault and every guess is reported.
4. **Writing is exact.** What is written follows the standard, never a habit of other programs that it forbids. Where the standard leaves something open, the form is used that states the meaning most clearly and that programs read alike. The specification says which form that is; the rationale says why.
5. **A fault is never written again.** A file that was read with faults is written in the correct form. Giving a file back byte for byte is not a requirement: for an unchanged file, copy it.
6. **The caller chooses what is tolerated,** fault by fault or by the known faults of a named program. It gets every fault with its place: the byte range in the file, the track and the time. So a program can show the list and let its user approve the file. Nothing is excused unless the caller asks for it.
7. **The features of the best MIDI crates and libraries.** Everything reasonable that others do better is included; what is left out has its reason in [features.md](research/features.md).
8. **The smallest possible delay for live messages.** Nothing in the crate makes a message wait that could be handed on or sent at once.
