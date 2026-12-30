// SPDX-License-Identifier: GPL-3.0-or-later
// How long AMD Redstone's two networks may take on the Neural Engine, for the two who ask: Setup's test (redstone-neural.h, neural.sh) and the bridge with every picture (redstone-turn.h). C and C++.
//
// A window has three pictures to go round. The next made one gets its own when the title's picture ahead of it shows, half a picture of the title before it is to show itself, and in that time go both
// networks, the three acts of the graphics chip and the way to the screen. If they take longer, the two gaps get uneven long before a picture is late. Simulated with the window of fake-chip.h on a
// screen of 120, networks of so many ms: at 30 pictures a second the gaps differ by 2 ms with 4.4, 6 with 7.2, 7 with 8.3 and 10 with 9.8, where the graphics chip by itself has 2 to 3. At 25 they
// differ by 6 with 9.8 and by 9 with 11, at 20 by 6 with 12.1 and by 9 with 14.1. Not much beyond that pictures are left out as well. So this is where they differ by about 8.
#pragma once

// took: what the title takes for a picture of its own. All in seconds: 9 ms at 30 a second, 11 at 25, 14 at 20.
static inline double rs_spare(double took) { return 0.3 * took - 0.001; }
// And the other way round: up to how many pictures a second there is time for networks that take `needs`.
static inline double rs_paces(double needs) { return 0.3 / (needs + 0.001); }
