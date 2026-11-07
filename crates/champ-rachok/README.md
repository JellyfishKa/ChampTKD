# champ-rachok

Adapter between the Rachok device frames and the rules layer in `champ-bout`.

## Handsets

- Judge numbers in frames follow assignment order, not handset position. Nothing maps a number to a chair.
- Sparring with 4 handsets is the normal case. The fifth cell is never a vote in sparring and is forced to 0 in the state.
- Sparring with fewer than 4 assigned: a judge with no handset stays at 0 on both sides and reads as a draw vote.
- Tul needs 5 handsets. A frame carries no presence, so the count comes from the assignment on "Проверка оборудования", not from this adapter, and `derive_tul` has no case for an absent judge.

## Message for stage 3

Tul with fewer than 5 assigned handsets shows: "Для туля нужны 5 пультов".
