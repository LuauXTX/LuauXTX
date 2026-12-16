# Serialization

## UTF-16

```luau
local utf16 = require("@xtx/serde/utf16")
local options = {endian = "little", nullTerminated = true}
local bytes = utf16.encode("Hello 🌍", options)
assert(utf16.decode(bytes, options) == "Hello 🌍")
```

The native codec is also available as `@luauxtx/serde/utf16`. Encoding
accepts valid UTF-8 text and returns a Luau buffer. Decoding accepts a
buffer and returns a UTF-8 string. Neither operation needs FFI permission.

| Option | Default | Layout and validation |
| --- | --- | --- |
| `endian` | `"little"` | Each 16-bit unit uses the specified byte order. `"big"` is also supported. Supplementary characters use high then low surrogates. |
| `bom` | `false` | With `true`, encode prefixes FF FE (little) or FE FF (big). Decode requires and consumes that marker, infers byte order, and rejects a conflicting explicit endian. With `false` a leading U+FEFF is data. |
| `nullTerminated` | `false` | With `true`, append or require and remove exactly one final 00 00 unit. Embedded and additional trailing U+0000 characters are preserved. |

Odd byte counts, unpaired surrogates and invalid UTF-8 raise errors. For
example, little-endian `"A😀"` encodes to `41 00 3D D8 00 DE`. For a
null-terminated native string, reject embedded nulls if the receiving API
stops at the first one. In an [FFI-enabled script](ffi.md), allocate
`ffi.alloc(buffer.len(bytes))`, copy with `memory:write(0, buffer.tostring(bytes))`
and keep the allocation alive for as long as the native code uses it.
Free it with `memory:free()` once the native code is finished.

## JSON

```luau
local json = require("@luauxtx/serde/json")
local data = json.decode([[{"options":{},"items":[false,null,"\u2605"]}]])
assert(data.items[2] == json.null)
data.options.output = "archive"
print(json.pretty(data))
```

| API | Behavior |
| --- | --- |
| `json.decode(text, limit?)` | Parse a single UTF-8 JSON value. Optional nonnegative byte limit, default 2 MiB. Errors identify the malformed input or exceeded limit. |
| `json.encode(value)` | Compact JSON. Object keys are sorted. Strings escape quotes, backslashes and all ASCII controls. |
| `json.pretty(value)` | Same values and key order as `encode`, with two-space indentation and a final newline. |
| `json.null` | Frozen sentinel for explicit JSON null, including the top-level value. Encoding Luau `nil` still produces `null`. |
| `json.emptyObject()` | New mutable object that serializes as `{}` when empty. |
| `json.object(value)` | Test whether a table has object shape. |
| `json.isArray(value)` | Test for a dense array with keys 1 through its length. |

The decoder rejects duplicate keys (including equivalent Unicode escapes),
unpaired surrogates, invalid escapes, raw control bytes, invalid numbers and
trailing input. Input and output are limited to 64 levels below the root and
100,000 values. Non-finite numbers, cyclic data, mixed keys and sparse arrays
raise errors. Numbers use Luau's numeric precision. Store large identifiers
as strings when exact decimal digits matter.

### Compatibility notes

- Explicit nulls used to disappear during decoding. Compare with `json.null`
  to distinguish them from absent keys. This preserves array positions.
- An ordinary empty Luau table still encodes as `[]`. A decoded empty
  object stays `{}`. Populated tables follow their current keys, so an
  empty list can later be populated as a string-keyed map. To build an
  object that remains an object when emptied, start with `json.emptyObject()`.
- Use `pcall(json.decode, text, limit)` to handle malformed data. For trusted
  larger documents pass the desired byte limit explicitly.

See [examples/json.luau](../examples/json.luau).

## TOML and YAML

`@xtx/serde/toml` supports scalar values and nested sections.
`@xtx/serde/yaml` supports block mappings, block sequences and scalar values.
These modules implement subsets of their formats. TOML arrays and dates,
YAML anchors, block strings and general flow syntax are outside their scope.

Both modules expose synchronous `encode` and `decode`. They sort mapping keys,
respect quoted separators and comments, handle escaped strings and reject
duplicate keys, cyclic tables and excessive nesting. YAML explicit nulls
use `yaml.null`, the same sentinel as `json.null`. TOML has no null value.

```luau
local toml = require("@xtx/serde/toml")
local yaml = require("@xtx/serde/yaml")
local data = toml.decode('[backup]\nname = "copy #1"')
assert(yaml.decode(yaml.encode(data)).backup.name == "copy #1")
```
