/* Fresh-process driver for the conventional C-compatible byte harness ABI. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#define MAX_INPUT (16u * 1024u * 1024u)
extern int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size);
int main(void) {
    uint8_t *data = malloc(MAX_INPUT + 1u);
    if (!data) return 88;
    size_t n = fread(data, 1, MAX_INPUT + 1u, stdin);
    if (ferror(stdin) || n > MAX_INPUT) { free(data); return 88; }
    int code = LLVMFuzzerTestOneInput(data, n);
    free(data);
    return code;
}
