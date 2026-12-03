#pragma once

#include <string>
#include <vector>

// UI tests for borealis "hidden state" (focus, focus stack, deletion pool, remembered focus,
// touch responders): every main-loop iteration brls::Integrity checks that none of those
// pointers dangles. Started from the command line, after the main activity is pushed:
//
//   --uitest scenarios               scripted cases that used to leave dangling pointers
//   --uitest monkey <seed> <steps>   random controller input over the real app
//   --uitest-noscrub                 (with either) turn off borealis' pointer clearing, to
//                                    see the checker catch what the clearing prevents
//
// Ends the process: exit code 0 = no problem found, 1 = problems (listed in the log).
namespace uitest {
bool wanted(int argc, char* argv[]);
void start(int argc, char* argv[]);
}
