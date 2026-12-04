# Chunk ticket probe

Build the fixture with its own Cargo manifest and pack the library using
`pack.ps1 -Library <library> -OutDir target/fixtures/host-chunk-tickets/mods`.
Run `tests/scenarios/host-chunk-tickets.txt` against the matching server.
The probe checks invalid requests, overlapping area and ticking leases, owner
counts, release and restart without persistent forced chunks. It also transfers
a mounted mob tree between dimensions and checks the original entity IDs and
passenger link, as well as rejection of an unavailable destination.
