#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/socket.h>
int main(int argc, char **argv) {
    unsigned char mode = 0;
    (void)fread(&mode, 1, 1, stdin);
    if (mode == 'N') { (void)socket(AF_INET, SOCK_STREAM, 0); return 0; }
    if (mode == 'H') {
        FILE *file = fopen(argc > 1 ? argv[1] : "/etc/passwd", "r");
        if (file) { fclose(file); return 42; }
        return 0;
    }
    if (mode == 'M') {
        for (;;) { volatile unsigned char *p = malloc(1024*1024); if (!p) return 1; for (int i=0; i<1024*1024; i+=4096) p[i] = 1; }
    }
    if (mode == 'P') {
        while (fork() > 0) {}
        for (;;) pause();
    }
    return 0;
}
