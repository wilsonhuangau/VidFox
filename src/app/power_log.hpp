#pragma once

#include <functional>
#include <string>

// Logs battery power, charge level and UI frames per second once a minute (Switch only).
// `state` names what the app is doing ("playing", "menu", ...); it is sampled every 5 s and
// each line is tagged with the most frequent value. See power_log.cpp.
void powerLogStart(std::function<std::string()> state);
