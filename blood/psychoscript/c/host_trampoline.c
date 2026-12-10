#include <stddef.h>
#include <stdint.h>

typedef int64_t (*ps_host_invoke_t)(
    uint64_t user_data,
    uint64_t call_id,
    const uint8_t *path_ptr, size_t path_len,
    const uint8_t *args_ptr, size_t args_len,
    const uint8_t *lent_ptr, size_t lent_len,
    uint32_t lent_elem_kind,
    uint8_t *out_ptr, size_t out_len);

typedef int64_t (*ps_ns_keys_t)(
    uint64_t user_data,
    const uint8_t *path_ptr, size_t path_len,
    uint8_t *out_ptr, size_t out_len);

__attribute__((visibility("hidden")))
int64_t ps_c_invoke_host(
    uint64_t fp,
    uint64_t user_data,
    uint64_t call_id,
    const uint8_t *path_ptr, size_t path_len,
    const uint8_t *args_ptr, size_t args_len,
    const uint8_t *lent_ptr, size_t lent_len,
    uint32_t lent_elem_kind,
    uint8_t *out_ptr, size_t out_len) {
    if (fp == 0) return -2;
    return ((ps_host_invoke_t)(uintptr_t)fp)(
        user_data, call_id,
        path_ptr, path_len,
        args_ptr, args_len,
        lent_ptr, lent_len,
        lent_elem_kind,
        out_ptr, out_len);
}

__attribute__((visibility("hidden")))
int64_t ps_c_invoke_ns_keys(
    uint64_t fp,
    uint64_t user_data,
    const uint8_t *path_ptr, size_t path_len,
    uint8_t *out_ptr, size_t out_len) {
    if (fp == 0) return -3;
    return ((ps_ns_keys_t)(uintptr_t)fp)(
        user_data,
        path_ptr, path_len,
        out_ptr, out_len);
}