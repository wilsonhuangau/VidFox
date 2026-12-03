#pragma once

#include <string>
#include <vector>

namespace kz {

// One Kazumi-format rule, as loaded by the Rust core
// (rust/src/rule.rs). Only XPath mode runs natively.
struct Rule {
    std::string name;
    std::string version;
    std::string baseUrl;
    std::string searchUrl;
    std::string searchList;
    std::string searchName;
    std::string searchResult;
    std::string chapterRoads;
    std::string chapterResult;
    std::string userAgent;
    std::string referer;
    std::string searchMode = "xpath";
    std::string chapterMode = "xpath";
    bool usePost = false;
    bool isSupported = false;

    bool supported() const { return isSupported; }
    std::string effectiveReferer() const { return referer.empty() ? baseUrl : referer; }
};

class RuleStore {
public:
    static RuleStore& instance();

    // Loads rules from the bundled directory, then overrides them with the user's
    // downloaded copies (same name, higher priority).
    void load(const std::string& bundledDir, const std::string& userDir);

    std::vector<Rule> all() const;
    std::vector<Rule> enabled() const;  // known-playable sources first
    // Index in the list of sources known to play without a WebView, or -1.
    static int playableRank(const std::string& name);
    bool isEnabled(const std::string& name) const;
    void setEnabled(const std::string& name, bool on);

    // Downloads index.json and every rule into userDir. Returns the number updated.
    // Downloads the rules from a repository (empty url = the saved one).
    int updateFromRepo(const std::string& url, std::string* err);
    // Lists every rule file in a GitHub repository (including deprecated ones) and downloads
    // them. Returns the number updated, or -1 with *err set.
    int updateFromRepoAll(const std::string& url, std::string* err);
    std::string repo() const;
};

}  // namespace kz
