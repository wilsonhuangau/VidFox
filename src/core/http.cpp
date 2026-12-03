// Thin wrappers over the Rust core (rust/src/http.rs).
#include "core/http.hpp"

#include <nlohmann/json.hpp>

#include "core/rust.hpp"

namespace kz {

void httpGlobalInit() { kz_http_global_init(); }

HttpResponse httpFetch(const HttpRequest& req) {
    nlohmann::json j = {{"method", req.method}, {"url", req.url}, {"headers", req.headers}, {"timeout", req.timeoutSec}};
    KzHttpResponse out{};
    kz_http_fetch(j.dump().c_str(), reinterpret_cast<const uint8_t*>(req.body.data()), req.body.size(), &out);
    HttpResponse res;
    res.status = (long)out.status;
    res.body = takeBytes(out.body, out.body_len);
    res.effectiveUrl = take(out.effective_url);
    res.error = take(out.error);
    return res;
}

std::string urlEncodeComponent(const std::string& s) { return take(kz_url_encode_component(s.c_str())); }
std::string urlDecode(const std::string& s) { return take(kz_url_decode(s.c_str())); }
std::string urlResolve(const std::string& base, const std::string& ref) {
    return take(kz_url_resolve(base.c_str(), ref.c_str()));
}
std::string urlOrigin(const std::string& url) { return take(kz_url_origin(url.c_str())); }
std::string urlQueryParam(const std::string& url, const std::string& key) {
    return take(kz_url_query_param(url.c_str(), key.c_str()));
}

}  // namespace kz
