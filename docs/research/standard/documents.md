# All valid documents of the MIDI standard, with edition and where to get them

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations.

**Columns.** *Read*: O = the original; Oj = the original in AMEI's Japanese edition; S = only what others say about it; no = not read, only named here. *Where to get it*: "open" = without an account; "account" = the page of the MIDI Association asks for a free individual account.

**Publishers.** The MIDI Association (formerly MMA, [midi.org/specs](https://midi.org/specs)) and AMEI in Japan publish the standard together. AMEI's copies are open: [list of recommended practices](https://amei.or.jp/midistandardcommittee/RP&CAj.html) ("AMEI-RP" below), [MIDI 2.0 documents](https://amei-music.github.io/midi2.0-docs/ja/) ("AMEI-2").

**How the numbers work.** CA = confirmation of approval: an addition that is part of the standard. RP = recommended practice: advice in addition to it. M2-nnn: MIDI 2.0. The Association now gives new numbers to old documents too (MPE: RP-053 → M1-100).

## 1. MIDI 1.0: core

| Document | Edition | Read | Where to get it |
|---|---|---|---|
| MIDI 1.0 Detailed Specification (M1) | 4.2.1, 96-1-4; web edition of 1996 | O | [open](https://midi.org/midi-1-0-detailed-specification) |
| Complete MIDI 1.0, Japanese edition with all parts | 98.1 | Oj (files, tuning); else compared | [open](https://amei.or.jp/midistandardcommittee/MIDI1.0.pdf) |
| MIDI Time Code (RP-004, RP-008) | 4.2.1, 96-1-4 | O | [open](https://midi.org/midi-time-code) |
| MIDI Show Control (RP-002, RP-014) | 1.1.1, 96-1-4 | O | [open](https://midi.org/midi-show-control) |
| MIDI Machine Control (RP-013) | 1.0, 96-1-4 | O (scan; codes and forms, not every field) | [open](https://midi.org/midi-machine-control) |
| Standard MIDI Files (RP-001) | 1.0, revised February 1996, 96-1-4 | O, compared with Oj | [account](https://midi.org/standard-midi-files-specification) |
| General MIDI 1 (RP-003) | 1.0, 96-1-4 | O for the names of sounds and drums; else not studied in detail | [open](https://midi.org/general-midi-level-1) |
| General MIDI 1 Developer Guidelines | not recorded | no | [account](https://midi.org/general-midi-level-1-developer-guidelines) |
| Abridged MIDI 1.0 as IEC 63035 | 2017 | no | [IEC](https://webstore.iec.ch/en/publication/31626), CHF 260; adds nothing to the above |

Contained in M1 4.2.1, and so without a separate document: RP-005 bar marker, RP-006 time signature, RP-007 master volume and balance, RP-009 file dump, RP-010 sound controllers, RP-012 tuning. RP-011 was withdrawn. RP-038 is in no list; nothing was found on it.

## 2. MIDI 1.0: additions to the standard (CA)

All open in AMEI-RP, all read in the original except CA-033 (electrical). These documents have no version number, so the year identifies the edition; a second year = its revision or approval.

| No. | Subject | Year |
|---|---|---|
| CA-018 | File reference message | 1998/2001 |
| CA-019 | Sample dump: size, rate, name | 1998/2001 |
| CA-020 | Tuning: bank and dumps | 1999 |
| CA-021, amendment 1 | Scale/octave tuning | 1999, 2002 |
| CA-022 | Controller destination | 1999 |
| CA-023 | Key-based instrument control | 1999 |
| CA-024 | Global parameter control | 1999 |
| CA-025 | Master fine and coarse tuning | 1999 |
| CA-026 | RPN 5 modulation depth range | 1999 |
| CA-027 | General MIDI 2 on | 1999 |
| CA-028 | Bank offset for file reference | 2001 |
| CA-029 | Maximum instantaneous polyphony | 2002 |
| CA-030 | Mobile phone control | 2007 |
| CA-031 | High resolution velocity prefix (controller 88) | 2007 |
| CA-032 | MIDI Visual Control number | 2011 |
| CA-033 | 5-pin DIN electrical, 3.3 V (named only) | 2014 |
| CA-034 | RPN 6 MPE configuration | 2018 |
| CA-035 | MIDI-CI number (its text, version 1.0, is outdated) | 2018 |

## 3. MIDI 1.0: recommended practices

Open in AMEI-RP unless noted.

| No. | Subject | Edition, year | Read |
|---|---|---|---|
| RP-015 | Response to Reset All Controllers | revised 1998 | O |
| RP-016, MMA-0017 | Downloadable Sounds 1, its messages | [1.1b](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/dls1v11b.pdf) | no (not a MIDI format) |
| RP-017 | Lyric events | 1997 | O |
| RP-018 | Data increment, decrement | 1997 | O |
| RP-019A | Device name, program name events | revised 1999, 2001 | O |
| RP-020 | Default of scale/octave tuning | 1999 | O |
| RP-021 | Sound controller defaults | 1999 | O |
| RP-022 | RPN 1, 2 as channel tuning | 1999 | O |
| RP-023 | Names of controllers 91, 93 | 1999 | O |
| RP-024 | General MIDI 2 | 1.2a | O (messages, not sounds) |
| RP-025, amendments 1, 2 | Downloadable Sounds 2 | 2.2, 2006 | no |
| RP-026 | Language and display in files; two guides of AMEI | 1999 | O |
| RP-027 | MIDI over IEEE 1394 | 1.0, 2000 | no |
| RP-028 | Implementation chart, version 2 | 2007 | O |
| RP-029 | RMID | 2000 | O |
| RP-030, 031, 032, 039, 040, 042, 043, 045, 047 | XMF and its uses | 2001–2007; one volume "xmf-12", [account](https://midi.org/extensible-music-format-xmf) | O for what touches MIDI files, in the single letters |
| RP-033 | General MIDI Lite | 1.0, 2001 | O |
| RP-034, 035 | Scalable Polyphony MIDI and its profile | 1.0a, 2002–2004 | O (messages) |
| RP-036 | Pan formula | 2002 | O |
| RP-037 | Tuning in General MIDI 2 | 2002 | O |
| RP-041 | Mobile Downloadable Sounds | 1.0a, 2004 | no |
| RP-044 | Modulation range in General MIDI 2 | 2007 | O |
| RP-046 | Mobile phone control | 2007 | O (scan) |
| RP-048, amendment 1 | Mobile Musical Instrument | 2007, 2011; [open](https://midi.org/mobile-musical-instrument-specification) | no |
| RP-049 | Three-dimensional sound controllers | 2009 | O |
| RP-050 | MIDI Visual Control | 1.0, 2011 | O |
| RP-051 | ISMC | 2011 | the cover letter only; the text is on no open page |
| RP-052 | MIDI over Bluetooth Low Energy | 1.0, letter of 2015 | no (transport) |
| RP-053 → M1-100 | MPE | **1.1** ([account](https://midi.org/mpe-midi-polyphonic-expression)); 1.0 of 2018 open in AMEI-RP | O, both |
| RP-054 | TRS connectors | 2018 | no (plug) |
| no number | "MIDI Tuning Updated Specification": M1, CA-020, CA-021, RP-020 in one text | copyright 1999–2004, printed from the web in 2016; [account](https://midi.org/midi-tuning-updated-specification) | O |
| no number | Table of manufacturer numbers | a list that keeps changing; [open](https://midi.org/sysexidtable) | O |

## 4. MIDI 2.0: core

| No. | Title | Edition | Read | Where to get it |
|---|---|---|---|---|
| M2-100-U | MIDI 2.0 Specification Overview | 1.1 | opened, not studied | AMEI-2 |
| M2-101-UM | MIDI Capability Inquiry (MIDI-CI) | **1.2.1** | O | [open](https://midi.org/midi-ci-specification); AMEI-2 has 1.2 |
| M2-102-U | Common Rules for MIDI-CI Profiles | 1.1 | O, in outline | [open](https://midi.org/common-rules-for-midi-ci-profiles), AMEI-2 |
| M2-103-UM | Common Rules for Property Exchange | 1.2 | opened, not studied (not allowed in files) | [open](https://midi.org/common-rules-for-midi-ci-property-exchange) |
| M2-104-UM | UMP Format and MIDI 2.0 Protocol | 1.1.2 | O | [AMEI-2](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-104-UM_v1-1-2_UMP_and_MIDI_2-0_Protocol_Specification.pdf) |
| M2-115-U | Bit Scaling and Resolution | **1.0.2** | O | [AMEI, open](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-115-U_v1-0-2_MIDI%202.0%20Bit%20Scaling%20and%20Resolution.pdf) |
| M2-116-U | MIDI Clip File (SMF2) | 1.0 | O | [open](https://midi.org/midi-clip-file-specification-smf-midi-2-0), AMEI-2 |
| no number | MIDI Project Container File | **not published** | S | [page](https://midi.org/smf2-container-format-for-data-exchange) |

The Association also packs the core as a zip "20251218" ([account](https://midi.org/midi-2-0-core-specification-collection)). Outdated editions: UMP 1.0 ([AMEI, open](https://amei.or.jp/midistandardcommittee/MIDI2.0/MIDI2.0-DOCS/M2-104-UM_v1-0_UMP_and_MIDI_2-0_Protocol_Specification.pdf)), MIDI-CI 1.1a ([account](https://midi.org/midi-ci-version-1-1a)).

## 5. MIDI 2.0: Property Exchange resources

All open in AMEI-2. Read for number, edition and names; they are for dialogues between devices and never occur in a file.

| No. | Title | Edition | Resources |
|---|---|---|---|
| M2-105-UM | Foundational Resources | 1.1.1 | ResourceList, DeviceInfo, ChannelList, JSONSchema |
| M2-106-UM | Mode Resources | 1.01 | ModeList, CurrentMode |
| M2-107-UM | ProgramList Resource | 1.01 | ProgramList |
| M2-108-UM | Channel Resources | 1.01 | ChannelList and what it links |
| M2-109-UM | LocalOn Resource | 1.01 | LocalOn |
| M2-111-UM | Get and Set Device State | 1.0 | StateList, State |
| M2-112-UM | ExternalSync Resource | 1.0 | ExternalSync |
| M2-117-UM | Controller Resources | 1.0 | AllCtrlList, ChCtrlList, CtrlMapList |

M2-110 and M2-114 are in no list of either publisher.

## 6. MIDI 2.0: Profiles

Open in AMEI-2 unless noted. The number is the profile's own five bytes.

| No. | Profile | Edition | Number | Adds messages |
|---|---|---|---|---|
| M2-113-UM | Default Control Change Mapping | 1.0 | 7E 21 00 01 xx | no |
| M2-118-UM | General MIDI 2, function block | 1.0.0 | 7E 00 00 01 01 | no |
| M2-119-UM | General MIDI 2, single channel | 1.0.0 | 7E 20 02 01 01 | no |
| M2-120-UM | MPE | 2.0.3 | 7E 31 00 01 01 | RPN 20/20, 20/21 |
| M2-121-UM | Drawbar Organ | 1.0.2 | 7E 20 01 01 xx | RPN 40/30–41 |
| M2-122-UM | Rotary Speaker | 1.0.2 | 7E 22 00 01 01 | RPN 60/20–2D |
| M2-123-UM | Note-On Orchestral Articulation | 1.0 | 7E 21 01 01 01 | attribute types 10–17, RPN 20/22, 20/23, per-note controller 0C (playing position) |
| M2-125-UM | Default Drum Note Map | 1.0 | 7E 20 03 01 xx | no |
| M2-126-UM | Piano, with implementation guide M2-126-IG; reference files M2-126-RF (753 MB) | 1.0 | 7E 20 00 01 xx | RPN 41/00–0A, 41/20–2D, attribute type 4, per-note controllers 0D–0F, Flex Data 01 0D: [piano-profile.md](piano-profile.md); [account](https://midi.org/midi-ci-profile-for-piano) |

## 7. Transports (named only)

| Document | Edition | Where to get it |
|---|---|---|
| MIDI 1.0 cable, TRS plugs | M1, CA-033, RP-054 | above |
| USB MIDI 2.0 | May 2020 | AMEI-2; [usb.org](https://usb.org) |
| USB MIDI 1.0 | [1.0](https://usb.org/sites/default/files/midi10.pdf) | usb.org |
| Network MIDI 2.0 (UDP), M2-124-UM | **1.0.1** | [account](https://midi.org/network-midi-2-0); 1.0 in AMEI-2 |
| RTP-MIDI | [RFC 6295](https://www.rfc-editor.org/rfc/rfc6295), 2011 | open |
| Bluetooth Low Energy | RP-052 | AMEI-RP |
| IEEE 1394 | RP-027 | AMEI-RP |

By its own history, Network MIDI 2.0 version 1.0.1 has "Clarifications and Errata Fixes" compared with 1.0. The two were not compared here, because it is a transport.
