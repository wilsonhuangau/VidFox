#pragma once

#include <map>
#include <string>

namespace kz {

constexpr const char* kDefaultUA =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) "
    "Chrome/131.0.0.0 Safari/537.36";

using Headers = std::map<std::string, std::string>;

struct HttpRequest {
    std::string method = "GET";
    std::string url;
    Headers headers;
    std::string body;          // already encoded (form or json)
    int timeoutSec = 15;
};

struct HttpResponse {
    long status = 0;
    std::string body;
    std::string effectiveUrl;
    std::string error;
    bool ok() const { return error.empty() && status >= 200 && status < 400; }
};

// HTTP and URL helpers are implemented in Rust (rust/src/http.rs, rust/src/util.rs).
void httpGlobalInit();
HttpResponse httpFetch(const HttpRequest& req);

std::string urlEncodeComponent(const std::string& s);
std::string urlDecode(const std::string& s);
// Resolves `ref` against `base` (RFC 3986). Returns `ref` unchanged if it cannot be resolved.
std::string urlResolve(const std::string& base, const std::string& ref);
std::string urlOrigin(const std::string& url);  // scheme://host[:port]
std::string urlQueryParam(const std::string& url, const std::string& key);

}  // namespace kz
