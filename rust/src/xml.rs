//! HTML parsing and XPath through libxml2. Only the leading fields of libxml2's structs are
//! declared; their offsets have been stable for decades (checked: ctx.node=8,
//! obj.nodesetval=8, set.nodeTab=8, node.type=8 on LP64).

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_void};

use crate::host::{cstr, from_cstr};

#[repr(C)]
struct XPathContext {
    doc: *mut c_void,
    node: *mut Node,
}

#[repr(C)]
struct XPathObject {
    ty: c_int,
    nodesetval: *mut NodeSet,
}

#[repr(C)]
struct NodeSet {
    node_nr: c_int,
    node_max: c_int,
    node_tab: *mut *mut Node,
}

#[repr(C)]
pub struct Node {
    _private: *mut c_void,
    ty: c_int,
}

const HTML_PARSE_RECOVER: c_int = 1;
const HTML_PARSE_NOERROR: c_int = 32;
const HTML_PARSE_NOWARNING: c_int = 64;
const HTML_PARSE_NONET: c_int = 2048;
const HTML_PARSE_NOBLANKS: c_int = 256;
const XPATH_NODESET: c_int = 1;
const XML_ELEMENT_NODE: c_int = 1;
const XML_ATTRIBUTE_NODE: c_int = 2;

extern "C" {
    fn htmlReadMemory(buf: *const c_char, size: c_int, url: *const c_char, enc: *const c_char, opts: c_int) -> *mut c_void;
    fn xmlFreeDoc(doc: *mut c_void);
    fn xmlXPathNewContext(doc: *mut c_void) -> *mut XPathContext;
    fn xmlXPathFreeContext(ctx: *mut XPathContext);
    fn xmlXPathEvalExpression(expr: *const u8, ctx: *mut XPathContext) -> *mut XPathObject;
    fn xmlXPathFreeObject(obj: *mut XPathObject);
    fn xmlDocGetRootElement(doc: *mut c_void) -> *mut Node;
    fn xmlNodeGetContent(node: *mut Node) -> *mut c_char;
    fn xmlGetProp(node: *mut Node, name: *const u8) -> *mut c_char;
    // xmlFree is a macro in thread-enabled builds, so the host calls it.
    fn kz_host_xml_free(p: *mut c_void);
}

#[derive(Clone, Copy)]
pub struct NodeRef(*mut Node);

unsafe fn take_xml_string(p: *mut c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = from_cstr(p);
    kz_host_xml_free(p as *mut c_void);
    s
}

impl NodeRef {
    pub fn text(self) -> String {
        if self.0.is_null() {
            return String::new();
        }
        unsafe { take_xml_string(xmlNodeGetContent(self.0)) }
    }

    pub fn attr(self, name: &str) -> String {
        if self.0.is_null() {
            return String::new();
        }
        let ty = unsafe { (*self.0).ty };
        if ty == XML_ATTRIBUTE_NODE {
            // Rules may select an attribute node directly (e.g. //a/@href).
            return self.text();
        }
        if ty != XML_ELEMENT_NODE {
            return String::new();
        }
        let n = cstr(name);
        unsafe { take_xml_string(xmlGetProp(self.0, n.as_ptr())) }
    }
}

pub struct Doc {
    doc: *mut c_void,
    ctx: *mut XPathContext,
}

impl Doc {
    pub fn parse(html: &[u8], url: &str) -> Doc {
        let u = cstr(url);
        let doc = unsafe {
            htmlReadMemory(
                html.as_ptr() as *const c_char,
                html.len() as c_int,
                u.as_ptr() as *const c_char,
                core::ptr::null(),
                HTML_PARSE_RECOVER | HTML_PARSE_NOERROR | HTML_PARSE_NOWARNING | HTML_PARSE_NONET | HTML_PARSE_NOBLANKS,
            )
        };
        let ctx = if doc.is_null() { core::ptr::null_mut() } else { unsafe { xmlXPathNewContext(doc) } };
        Doc { doc, ctx }
    }

    pub fn ok(&self) -> bool {
        !self.doc.is_null() && !self.ctx.is_null()
    }

    /// Kazumi (xpath_selector) evaluates rule expressions relative to the given node even when
    /// they start with "//"; mirror that by prefixing a dot.
    pub fn query(&self, expr: &str, base: Option<NodeRef>) -> Vec<NodeRef> {
        let mut out = Vec::new();
        if !self.ok() || expr.is_empty() {
            return out;
        }
        let root = unsafe { xmlDocGetRootElement(self.doc) };
        let node = base.map(|b| b.0).unwrap_or(root);
        if expr == "/" || expr == "//" || expr == "." {
            // Some rules use "//" for "this node".
            out.push(NodeRef(node));
            return out;
        }
        let e = if base.is_some() && expr.starts_with('/') { alloc::format!(".{expr}") } else { String::from(expr) };
        let ce = cstr(&e);
        unsafe {
            (*self.ctx).node = node;
            let r = xmlXPathEvalExpression(ce.as_ptr(), self.ctx);
            if r.is_null() {
                return out;
            }
            if (*r).ty == XPATH_NODESET && !(*r).nodesetval.is_null() {
                let set = &*(*r).nodesetval;
                for i in 0..set.node_nr.max(0) as usize {
                    out.push(NodeRef(*set.node_tab.add(i)));
                }
            }
            xmlXPathFreeObject(r);
        }
        out
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx.is_null() {
                xmlXPathFreeContext(self.ctx);
            }
            if !self.doc.is_null() {
                xmlFreeDoc(self.doc);
            }
        }
    }
}
