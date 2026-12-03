// Thin wrappers over the Rust core (rust/src/storage.rs).
#include "core/storage.hpp"

#include "core/rust.hpp"

namespace kz {

const std::string& dataRoot() {
    static std::string root = take(kz_data_root());
    return root;
}

std::string dataPath(const std::string& rel) { return dataRoot() + "/" + rel; }

bool readFile(const std::string& path, std::string& out) {
    size_t len = 0;
    uint8_t* p = kz_read_file(path.c_str(), &len);
    if (!p) return false;
    out = takeBytes(p, len);
    return true;
}

bool writeFile(const std::string& path, const std::string& data) {
    return kz_write_file(path.c_str(), reinterpret_cast<const uint8_t*>(data.data()), data.size());
}

bool makeDirs(const std::string& path) { return kz_make_dirs(path.c_str()) == 0; }
bool fileExists(const std::string& path) { return kz_file_exists(path.c_str()); }
long long fileSize(const std::string& path) { return (long long)kz_file_size(path.c_str()); }
bool removeTree(const std::string& path) { return kz_remove_tree(path.c_str()); }
std::string sanitizeFileName(const std::string& s) { return take(kz_sanitize_file_name(s.c_str())); }

}  // namespace kz
