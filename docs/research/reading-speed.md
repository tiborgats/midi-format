# How fast files are read

`midly` reads a file 1.4 to 1.9 times as fast as `midi-format`; the other three crates in the table take longer. A recording with 100,000 events, some 400 KB, takes `midi-format` about 5 ms.

| | midi-format 0.9.0 | midly 0.5.3 | midi_file 0.2.0 | oxideav-midi 0.0.6 | sim-lib-midi-smf 0.4.0 |
|---|---:|---:|---:|---:|---:|
| Reading throughput | 74–93 MB/s | 119–167 MB/s | 15–17 MB/s | 57–61 MB/s | 21–27 MB/s |
| Time per event | 43–50 ns | 25–31 ns | 239–252 ns | 60–72 ns | 136–192 ns |
| Memory while reading (vs. file size) | 12–15× | 11× | 35–42× | 35–42× | 95–115× |

## Where the difference comes from

- **`midi-format` goes through each track twice:** first to count the events and to see whether the track ends where the file says it does, then to read them. So it reserves exactly the memory that the events need. The first pass takes about 9 ns for an event.
- **It keeps more for each event:** which bytes of the file it came from, and how far it can be trusted. An event takes 48 bytes, in `midly` 32.
- **`midly` copies no texts and System Exclusive messages,** so your program has to keep the file in memory as long as it uses the events. In `midi-format` they stand on their own.

## How it was measured

Three sets of real piano recordings, 24 MB and about 6 million events each, already in memory. The numbers are the lowest and the highest result of the three sets, each the median of 9 passes. For the memory it is the file of each set that needed the most. AMD Ryzen 9 5950X (desktop processor) under Linux, Rust 1.100.1, release build with overflow checks, one processor core. The computer was busy with other work, so a difference of less than a quarter means little.

`midly` was measured without its feature `parallel`, which reads several tracks at the same time on several cores.

The program is in the repository at `docs/research/file-bench/src/main.rs`: `cargo run --release -- folder` in that folder, with the folder that holds your `.mid` files.
