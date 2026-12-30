# Translation between MIDI 1.0 and 2.0, and scaling of values

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations.

How values and messages are converted between MIDI 1.0 and MIDI 2.0. The crate does this in [`scale`](../../../src/scale.rs) and [`translate`](../../../src/translate/).

**Read in the original:**

- **M2-104** version 1.1.2, Appendix D ([AMEI copy](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-104-UM_v1-1-2_UMP_and_MIDI_2-0_Protocol_Specification.pdf)): the translation of messages.
- **M2-115** version 1.0.2, *MIDI 2.0 Bit Scaling and Resolution* (public [1.0.1 AMEI copy](https://amei.or.jp/midistandardcommittee/MIDI2.0/MIDI2.0-DOCS/M2-115-U_v1-0-1_MIDI_2-0_Bit_Scaling_and_Resolution.pdf)): the scaling. Where the two differ, M2-115 is right (M2-104 D.1).

All formulas were recalculated; every test value below agrees with the documents where they give one. Values that we calculated ourselves are marked "own". Senders and receivers always use the full width of a field (M2-115 §2, shall); a message does not say how many bits of a value were really measured.

## 1. What is mandatory

| Rule | Where | Force |
|---|---|---|
| A device that translates must support the **Default Translation** (D.1 to D.3) | App. D | shall |
| Other translations are allowed in addition; the user should be told | D.4 | may / should |
| 1.0 → 2.0 → 1.0 gives the same or equivalent messages. Not required if two different devices translate | D.1.1, D.1.2 | shall |
| Minimum stays minimum, maximum stays maximum, centre stays centre. For RPN with index 0–31 the maximum becomes FE00…, not FFFF… (M2-115 §4.2) | D.1.2 | shall |

## 2. The three ways to scale (M2-115)

| Way | For what | Where |
|---|---|---|
| **Min-Center-Max** | all values by default: velocity, pressure, pitch bend, all control changes, RPN with index (LSB) 32–127, all NRPN | §3.1 (shall) |
| **Zero-extension** with rounding down | RPN with index (LSB) 0–31, in every bank, because these older parameters are numbers of units (semitones, cents, program numbers) | §4.1 (shall) |
| **Stepped values** | choices and switches: the range is divided into equal parts | §5 |

### Min-Center-Max

Up from s bits to d bits (s > 1):

```
r = v << (d - s)
if v <= 2^(s-1):  return r
m = v & (2^(s-1) - 1)            // all but the top bit
shift m so that its s-1 bits stand directly under the bits already used
while m != 0:  r |= m;  m >>= s-1
return r
```

- One bit: 0 → 0, 1 → all ones.
- **Down: `v >> (s - d)`**, no rounding.
- 7 → 16 in one line: `v <= 64 ? v << 9 : v << 9 | (v & 63) << 3 | (v & 63) >> 3`.

### Zero-extension

- Up: `v << (d - s)`.
- Down: `(v + (1 << (s-d-1))) >> (s-d)`, held at the maximum (the sum needs one bit more than s). For other ways of scaling down the document leaves the choice to the manufacturer.
- Not for values of one bit.

### Stepped values

A choice among *count* values; range = 2^bits, so 128 for 7 bits; TRUNC removes the fraction:

- Send step *k* (0 … count−1): `TRUNC((range·k + count − 1) / count) + TRUNC(range / (2·count))`. For two choices: 0 and range − 1.
- Receive: `k = TRUNC(value · count / range)`.

At most range/2 steps are recommended, and 32 or fewer if the value may be reduced to 7 bits (§5.1). With 32-bit values the products need more than 32 bits. Checked: every step is found again for all counts from 2 to 64 at 7 bits, and from 2 to 200 at 16 and 32 bits (own).

## 3. Test values

**Min-Center-Max up:**

| 7 bits | → 16 bits | → 32 bits |
|---|---|---|
| 0 | 0000 | 00000000 |
| 1 | 0200 | 02000000 |
| 5 | 0A00 | 0A000000 |
| 10 | 1400 | 14000000 (own) |
| 30 | 3C00 | 3C000000 |
| 32 | 4000 | 40000000 |
| 64 | 8000 | 80000000 |
| 65 | 8208 (own) | 82082082 (own) |
| 70 | 8C30 | 8C30C30C |
| 87 | AEBA | AEBAEBAE |
| 96 | C104 | C1041041 |
| 120 | F1C7 | F1C71C71 |
| 127 | FFFF | FFFFFFFF |

| 14 bits | → 32 bits (own) | 16 bits | → 32 bits |
|---|---|---|---|
| 0 | 00000000 | 0005 | 00050000 |
| 1 | 00040000 | 001E | 001E0000 |
| 8191 | 7FFC0000 | 4000 | 40000000 |
| 8192 | 80000000 | 8000 | 80000000 |
| 8193 | 80040020 | 9C40 | 9C403880 |
| 12288 | C0020010 | C000 | C0008001 |
| 16382 | FFFBFFDF | FDE8 | FDE8FBD1 |
| 16383 | FFFFFFFF | FFFF | FFFFFFFF |

**Rounding down, 16 → 7** (zero-extension): 1400 → 10 · 15FF → 11 · 8000 → 64 · AE00 → 87 · AEBA → 87 · AF00 → 88 · FE00 → 127 · FFFF → 127.

Checked for all values: up and down again gives the first value back for every 7-bit number through 16 and 32 bits, and every 14-bit number through 32 bits.

## 4. MIDI 2.0 to 1.0 (D.2)

| Message | Result | Where |
|---|---|---|
| Note Off | velocity: top 7 bits. Attribute is lost | D.2.1 |
| Note On | velocity: top 7 bits; **if that is 0, send 1** | D.2.1 |
| Note On, if controller 88 is supported | 14 bits; at least 0080 | D.2.1 |
| Poly pressure, control change, channel pressure | top 7 bits | D.2.1, D.2.2 |
| Registered controller | four messages: 101 bank, 100 index, 6 top 7 bits, 38 next 7 bits | D.2.3 |
| Assignable controller | the same with 99, 98 | D.2.3 |
| Program change, B = 0 | program change alone | D.2.4 |
| Program change, B = 1 | controller 0, controller 32, program change | D.2.4 |
| Pitch bend | top 14 bits, low byte first | D.2.5 |
| System messages | the same bytes | D.2.6 |
| SysEx 7 | F0, all data, F7 | D.2.7 |
| Relative controllers, per-note controllers, per-note management, per-note pitch bend | **not translated** by default | D.2.8 |
| SysEx 8, Mixed Data Set, Utility | cannot be sent to a system without UMP | D.2.9 |
| Flex Data, UMP Stream | not mentioned at all in Appendix D | Appendix D |
| Group | not mentioned; it is lost, or becomes the port | Appendix D |

## 5. MIDI 1.0 to 2.0 (D.3)

| Message | Result | Where |
|---|---|---|
| Note On, velocity 0 | **Note Off with velocity 8000** | D.3.1, shall |
| Note On 1–127, Note Off | velocity 7 → 16; attribute type and value 0 | D.3.1, shall |
| Poly pressure, channel pressure | 7 → 32 | D.3.2, D.3.5 |
| Control change | 7 → 32, each by itself | D.3.3 |
| Pair 1–31 with 33–63 | should **not** be joined; stays two messages | D.3.3, should |
| 96, 97 | stay control changes, and have no effect on RPN in MIDI 2.0. Should not become relative controllers | D.3.3 |
| 6, 38, 98–101 | not sent; the translator keeps them and sends **one** registered or assignable controller, 14 → 32 | D.3.3, shall |
| … when | at 38; or at the next 6; or when 98–101 begin a new parameter | D.3.3, should |
| … or | after a short wait following 6, because some devices never send 38 (no length given) | D.3.3, may |
| Parameter 7F/7F (null) | not translated | D.3.3 |
| 0, 32 | not sent; go into the next program change | D.3.3, shall |
| Program change | with bank and B = 1 if a bank is known, else B = 0 and zeros | D.3.4 |
| Pitch bend | 14 → 32 | D.3.6 |
| System messages | the same bytes | D.3.7 |
| System Exclusive | SysEx 7 without F0 and F7 | D.3.7 |

In a **file** no waiting time is needed: the program sees whether a 38 follows a 6. Only for the last 6 without a 38 does it have to decide.

## 6. What a meta event becomes

No document has a rule for turning a Standard MIDI File into a Clip File. Our own table of counterparts is in [clip-file.md](clip-file.md) section 4. Can be converted exactly: tempo (1 µs = 100 units of 10 ns), numerator, power of the denominator (1/2^dd in both; but see [ambiguities](ambiguities.md) for 2^0), number of 1/32. Cannot be converted exactly, or not at all: major/minor to a tonic, texts in unknown encoding, markers, cue points, the port, device and program names, sequencer-specific events, SMPTE offset, divisions in SMPTE frames. What the crate does with each is in [section 7 of the specification](../../specification.md#7-from-one-kind-to-the-other).
