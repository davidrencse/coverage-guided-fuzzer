/* Intentional local testing failures; never install as a production utility. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(int argc, char **argv) {
    unsigned char data[4096];
    FILE *input = argc == 2 ? fopen(argv[1], "rb") : stdin;
    if (!input) return 1;
    size_t n = fread(data, 1, sizeof(data), input);
    if (input != stdin) fclose(input);
    if (n >= 4 && !memcmp(data, "HANG", 4)) { for (;;) pause(); }
    if (n >= 5 && !memcmp(data, "CRASH", 5)) abort();
    if (n >= 4 && !memcmp(data, "EXIT", 4)) return 42;
    if (n >= 5 && !memcmp(data, "FLOOD", 5)) { for (int i = 0; i < 10000; ++i) puts("diagnostics diagnostics diagnostics"); }
    if (n > 0 && data[0] == 'F') {
        if (n > 1 && data[1] == 'U') {
            if (n > 2 && data[2] == 'Z') {
                if (n > 3 && data[3] == 'Z') abort();
                return 0;
            }
            return 0;
        }
        return 0;
    }
    return 0;
}
