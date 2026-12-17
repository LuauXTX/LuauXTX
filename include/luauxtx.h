#ifndef LUAUXTX_H
#define LUAUXTX_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
#define LUAUXTX_ABI_VERSION 1
typedef struct LuauXtxRuntime LuauXtxRuntime;

uint32_t luauxtx_abi_version(void);
LuauXtxRuntime *luauxtx_init(void);
/* Only pass trusted bundle bytes produced by the matching compiler.
   Load and execute return zero for success. Input storage is borrowed. */
int32_t luauxtx_load_bundle(LuauXtxRuntime *, const uint8_t *bytes, size_t length);
/* Application arguments only, UTF-8, NUL terminated. Run on the main thread. */
int32_t luauxtx_execute(LuauXtxRuntime *, size_t argc, const char *const *argv);
/* Borrowed until the next load, execute or shutdown. */
const char *luauxtx_last_error(const LuauXtxRuntime *);
void luauxtx_shutdown(LuauXtxRuntime *);
#ifdef __cplusplus
}
#endif
#endif
