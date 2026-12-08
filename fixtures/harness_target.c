#include <stdint.h>
#include <stdlib.h>
int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size) {
    if (size >= 3 && data[0] == 'B' && data[1] == 'U' && data[2] == 'G') abort();
    return 0;
}
