#!/usr/bin/env python3
# Ported from ProteoWizard pwiz/data/common/cvgen.cpp at ed8dc8a (Apache-2.0). See NOTICE.
"""Generate crates/cv/src/generated.rs from ProteoWizard's cvgen output.

ProteoWizard commits the output of its `cvgen` program (pwiz/data/common/cv.hpp
and cv.cpp, generated from psi-ms.obo, unit.obo and unimod.obo). Reading that
output, instead of re-running an OBO parser, reproduces pwiz's CVID enum names
(including its escaping and de-duplication rules), its term table, relations,
synonyms exactly. UNIMOD rows keep accession, name and relations only
(definitions and property values are left out; the rows are under the Design
Science License, see crates/cv/LICENSE-unimod.txt). psi-ms.obo is read only for the
`has_value_type` relationship, which cvgen does not keep.

Usage (stdlib only, no network):

    python3 crates/cv/tools/gen_cv.py [PWIZ_DATA_COMMON_DIR] [OUTPUT_RS]

PWIZ_DATA_COMMON_DIR defaults to ~/.cache/msconvert-rs/pwiz/pwiz/data/common
(a checkout of ProteoWizard at ed8dc8ae3592fc6e5372a8eeb8acb2332c5ed35d).
"""

import hashlib
import os
import re
import sys

PWIZ_COMMIT = "ed8dc8ae3592fc6e5372a8eeb8acb2332c5ed35d"
ENUM_BLOCK_SIZE = 100000000


def c_unescape(body):
    """Decode the body of a C string literal (without the quotes) to str."""
    out = bytearray()
    i = 0
    raw = body.encode("utf-8")
    n = len(raw)
    simple = {
        ord("n"): 10, ord("t"): 9, ord("r"): 13, ord("a"): 7, ord("b"): 8,
        ord("f"): 12, ord("v"): 11, ord("\\"): 92, ord("'"): 39, ord('"'): 34,
        ord("?"): 63,
    }
    while i < n:
        c = raw[i]
        if c != 0x5C:
            out.append(c)
            i += 1
            continue
        i += 1
        e = raw[i]
        if e in simple:
            out.append(simple[e])
            i += 1
        elif e == ord("x"):
            j = i + 1
            while j < n and chr(raw[j]) in "0123456789abcdefABCDEF":
                j += 1
            out.append(int(raw[i + 1:j], 16) & 0xFF)
            i = j
        elif chr(e) in "01234567":
            j = i
            while j < n and j < i + 3 and chr(raw[j]) in "01234567":
                j += 1
            out.append(int(raw[i:j], 8) & 0xFF)
            i = j
        else:
            raise ValueError("unknown escape \\%s in %r" % (chr(e), body))
    return out.decode("utf-8")


def tokenize_initializer(line):
    """Split a C aggregate initializer line `{A, "b", c},` into tokens.

    Returns a list where string literals are decoded str values and other
    tokens are bare identifiers or numbers (also str, but flagged by a
    tuple ('id', value))."""
    s = line.strip()
    assert s.startswith("{") and s.endswith("},"), line
    s = s[1:-2]
    tokens = []
    i = 0
    n = len(s)
    while i < n:
        c = s[i]
        if c in " ,":
            i += 1
        elif c == '"':
            j = i + 1
            while s[j] != '"':
                j += 2 if s[j] == "\\" else 1
            tokens.append(("str", c_unescape(s[i + 1:j])))
            i = j + 1
        else:
            j = i
            while j < n and s[j] not in " ,":
                j += 1
            tokens.append(("id", s[i:j]))
            i = j
    return tokens


def array_lines(text, start_marker, end_marker):
    start = text.index(start_marker)
    end = text.index(end_marker, start)
    body = text[start:end].splitlines()
    return [l for l in body[2:] if l.strip().startswith("{")]


def parse_hpp(path):
    """Return (enum name -> value, alias name -> primary name, obo headers)."""
    text = open(path, encoding="utf-8").read()
    enum_body = text[text.index("enum PWIZ_API_DECL CVID"):text.index("}; // enum CVID")]
    values = {}
    aliases = {}
    order = []
    for line in enum_body.splitlines():
        m = re.match(r"^\s+(\w+) = (-?\d+|\w+),?$", line)
        if not m:
            continue
        name, rhs = m.group(1), m.group(2)
        if re.match(r"^-?\d+$", rhs):
            values[name] = int(rhs)
        else:
            aliases[name] = rhs
        order.append(name)
    headers = {}
    current = None
    for line in text.splitlines():
        m = re.match(r"^// \[(.+\.obo)\]$", line)
        if m:
            current = m.group(1)
            headers[current] = []
            continue
        if current and line.startswith("//   "):
            headers[current].append(line[5:])
        elif current and line == "//":
            current = None
    return values, aliases, order, headers


def parse_obo_value_types(path):
    """Map accession -> [xsd types] from `relationship: has_value_type` lines."""
    result = {}
    term_id = None
    in_term = False
    for line in open(path, encoding="utf-8"):
        line = line.rstrip("\n")
        if line.startswith("["):
            in_term = line == "[Term]"
            term_id = None
            continue
        if not in_term:
            continue
        if line.startswith("id: "):
            term_id = line[4:].strip()
        m = re.match(r"^relationship: has_value_type (\S+)", line)
        if m and term_id:
            result.setdefault(term_id, []).append(m.group(1))
    return result


def rust_str(s):
    out = ['"']
    for ch in s:
        o = ord(ch)
        if ch == "\\":
            out.append("\\\\")
        elif ch == '"':
            out.append('\\"')
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\r":
            out.append("\\r")
        elif ch == "\t":
            out.append("\\t")
        elif o < 0x20 or o == 0x7F:
            out.append("\\u{%x}" % o)
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        h.update(f.read())
    return h.hexdigest()


def main():
    src = sys.argv[1] if len(sys.argv) > 1 else os.path.expanduser(
        "~/.cache/msconvert-rs/pwiz/pwiz/data/common")
    here = os.path.dirname(os.path.abspath(__file__))
    out_path = sys.argv[2] if len(sys.argv) > 2 else os.path.join(here, "..", "src", "generated.rs")

    hpp = os.path.join(src, "cv.hpp")
    cpp = os.path.join(src, "cv.cpp")
    obo_files = ["psi-ms.obo", "unimod.obo", "unit.obo"]

    values, aliases, enum_order, headers = parse_hpp(hpp)
    cpp_text = open(cpp, encoding="utf-8").read()

    def cvid_of(name):
        if name in values:
            return values[name]
        return values[aliases[name]]

    # termInfos_
    terms = []
    for line in array_lines(cpp_text, "const TermInfo termInfos_[] =", "}; // termInfos_"):
        t = tokenize_initializer(line)
        assert len(t) == 5, line
        enum_name = t[0][1]
        terms.append({
            "enum": enum_name,
            "cvid": cvid_of(enum_name),
            "id": t[1][1],
            "name": t[2][1],
            "def": t[3][1],
            "obsolete": t[4][1] == "true",
            "is_a": [], "part_of": [], "other": [], "syn": [], "prop": [],
        })
    by_enum = {t["enum"]: t for t in terms}
    cvids = [t["cvid"] for t in terms]
    # termInfos_ is in OBO-file order, each file's terms sorted by numeric id
    # irrespective of prefix; pwiz cvids() returns this order, so keep it and
    # emit a separate CVID-sorted index for lookups.
    sorted_index = sorted(range(len(terms)), key=lambda i: terms[i]["cvid"])
    assert len(set(cvids)) == len(cvids), "duplicate CVIDs"

    for line in array_lines(cpp_text, "CVIDPair relationsIsA_[] =", "}; // relationsIsA_"):
        a, b = tokenize_initializer(line)
        by_enum[a[1]]["is_a"].append(cvid_of(b[1]))
    for line in array_lines(cpp_text, "CVIDPair relationsPartOf_[] =", "}; // relationsPartOf_"):
        a, b = tokenize_initializer(line)
        by_enum[a[1]]["part_of"].append(cvid_of(b[1]))
    for line in array_lines(cpp_text, "OtherRelationPair relationsOther_[] =", "}; // relationsOther_"):
        a, rel, b = tokenize_initializer(line)
        by_enum[a[1]]["other"].append((rel[1], cvid_of(b[1])))
    for line in array_lines(cpp_text, "CVIDStringPair relationsExactSynonym_[] =", "}; // relationsExactSynonym_"):
        a, syn = tokenize_initializer(line)
        by_enum[a[1]]["syn"].append(syn[1])
    for line in array_lines(cpp_text, "PropertyValuePair propertyValue_[] =", "}; // propertyValue_"):
        a, name, value = tokenize_initializer(line)
        by_enum[a[1]]["prop"].append((name[1], value[1]))

    # UNIMOD (Design Science License, crates/cv/LICENSE-unimod.txt): keep accession, name
    # and relations only; emit no definition and no property values.
    for t in terms:
        if t["id"].startswith("UNIMOD:"):
            t["def"] = ""
            t["prop"] = []

    # pwiz stores otherRelations and propertyValues in std::multimap: ordered by
    # key, insertion order kept within a key. Python's sort is stable.
    for t in terms:
        t["other"].sort(key=lambda p: p[0].encode("utf-8"))
        t["prop"].sort(key=lambda p: p[0].encode("utf-8"))

    # CV map (cvMap_ in CVTermData)
    cv_versions = dict(re.findall(r'cvMap_\["(\w+)"\]\.version = "([^"]*)";', cpp_text))
    prefixes = re.findall(r'^    "(\w+)",$',
                          cpp_text[cpp_text.index("const char* oboPrefixes_[] ="):], re.M)
    prefixes = prefixes[:len(cv_versions)]
    full_names = dict(re.findall(r'cvMap_\["(\w+)"\]\.fullName = "([^"]*)";', cpp_text))
    uris = dict(re.findall(r'cvMap_\["(\w+)"\]\.URI = "([^"]*)";', cpp_text))
    uris["PEFF"] = uris["MS"]  # cvMap_["PEFF"].URI = cvMap_["MS"].URI;

    value_types = parse_obo_value_types(os.path.join(src, "psi-ms.obo"))

    o = []
    w = o.append
    w("// Ported from ProteoWizard pwiz/data/common/cv.hpp and cv.cpp at ed8dc8a (Apache-2.0). See NOTICE.")
    w("// @generated by crates/cv/tools/gen_cv.py -- do not edit by hand.")
    w("//")
    w("// ProteoWizard commit: %s" % PWIZ_COMMIT)
    for f in ["cv.hpp", "cv.cpp"] + obo_files:
        w("// %-11s sha256 %s" % (f, sha256(os.path.join(src, f))))
    for obo, lines in headers.items():
        w("// [%s]" % obo)
        for l in lines:
            if l.startswith(("format-version", "data-version", "date", "property_value: owl:versionInfo")):
                w("//   %s" % l)
    w("")
    w("use crate::{CVID, CVTermInfo};")
    w("")
    w("/// The ProteoWizard commit whose generated `cv.hpp`/`cv.cpp` this table reproduces.")
    w("pub const PWIZ_COMMIT: &str = %s;" % rust_str(PWIZ_COMMIT))
    w("")
    w("/// Ontology prefixes in pwiz `oboPrefixes_` order; the index is the CVID block multiplier.")
    w("pub const OBO_PREFIXES: &[&str] = &[%s];" % ", ".join(rust_str(p) for p in prefixes))
    w("")
    w("/// `(prefix, id, URI, fullName, version)` rows of pwiz `CVTermData::cvMap_`.")
    w("pub(crate) const CV_ROWS: &[(&str, &str, &str, &str, &str)] = &[")
    for p in sorted(cv_versions):
        w("    (%s, %s, %s, %s, %s)," % (rust_str(p), rust_str(p), rust_str(uris.get(p, "")),
                                       rust_str(full_names.get(p, "")), rust_str(cv_versions[p])))
    w("];")
    w("")
    w("/// CVID constants with pwiz enum names (`MS_ms_level`, `UO_second`, ...),")
    w("/// including the PSI-MS exact-synonym aliases pwiz emits into its enum.")
    w("#[allow(non_upper_case_globals)]")
    w("pub mod cvids {")
    w("    use crate::CVID;")
    for name in enum_order:
        w("    /// pwiz `pwiz::cv::%s`" % name)
        w("    pub const %s: CVID = CVID(%d);" % (name, cvid_of(name)))
    w("}")
    w("")
    w("/// Indexes into [`TERMS`] sorted by CVID, for binary search.")
    w("pub(crate) static SORTED_INDEX: &[u32] = &[")
    for k in range(0, len(sorted_index), 16):
        w("    %s," % ", ".join(str(i) for i in sorted_index[k:k + 16]))
    w("];")
    w("")
    w("/// Every term pwiz knows, in pwiz `termInfos_` (and `cvids()`) order, with relations.")
    w("pub(crate) static TERMS: &[CVTermInfo] = &[")
    for t in terms:
        parts = [
            "cvid: CVID(%d)" % t["cvid"],
            "enum_name: %s" % rust_str(t["enum"]),
            "id: %s" % rust_str(t["id"]),
            "name: %s" % rust_str(t["name"]),
            "def: %s" % rust_str(t["def"]),
            "is_obsolete: %s" % ("true" if t["obsolete"] else "false"),
            "parents_is_a: &[%s]" % ", ".join("CVID(%d)" % c for c in t["is_a"]),
            "parents_part_of: &[%s]" % ", ".join("CVID(%d)" % c for c in t["part_of"]),
            "other_relations: &[%s]" % ", ".join("(%s, CVID(%d))" % (rust_str(r), c) for r, c in t["other"]),
            "exact_synonyms: &[%s]" % ", ".join(rust_str(s) for s in t["syn"]),
            "property_values: &[%s]" % ", ".join("(%s, %s)" % (rust_str(a), rust_str(b)) for a, b in t["prop"]),
            "value_types: &[%s]" % ", ".join(rust_str(v) for v in value_types.get(t["id"], [])),
        ]
        w("    CVTermInfo { %s }," % ", ".join(parts))
    w("];")
    w("")

    with open(out_path, "w", encoding="utf-8", newline="\n") as f:
        f.write("\n".join(o))
    print("wrote %s: %d terms, %d enum names (%d aliases), prefixes %s, versions %s"
          % (out_path, len(terms), len(enum_order), len(aliases), prefixes, cv_versions))


if __name__ == "__main__":
    main()
