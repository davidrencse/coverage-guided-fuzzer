/* Trusted fresh-process launcher. fd 0 is a private supervisor socket, replaced
 * by the input file before exec so the target cannot forge terminal status. */
#define _GNU_SOURCE
#include <stdint.h>
#include <stdlib.h>
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/wait.h>
#include <sys/prctl.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <sys/syscall.h>
#include <sched.h>

static int deny_descendant_processes(void) {
    /* The trusted-fixture profile without cgroups is single-threaded. Prevent
     * process creation and process-group escape so group cleanup is complete. */
    struct sock_filter filter[] = {
        BPF_STMT(BPF_LD|BPF_W|BPF_ABS, 4),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, 0xc000003e, 1, 0),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_KILL_PROCESS),
        BPF_STMT(BPF_LD|BPF_W|BPF_ABS, 0),
        BPF_JUMP(BPF_JMP|BPF_JGE|BPF_K, 0x40000000, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_KILL_PROCESS),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, SYS_clone3, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_ERRNO|ENOSYS),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, SYS_fork, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_TRAP),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, SYS_vfork, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_TRAP),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, SYS_unshare, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_TRAP),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, SYS_setns, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_TRAP),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, SYS_clone, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_TRAP),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, SYS_setsid, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_TRAP),
        BPF_JUMP(BPF_JMP|BPF_JEQ|BPF_K, SYS_setpgid, 0, 1),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_TRAP),
        BPF_STMT(BPF_RET|BPF_K, SECCOMP_RET_ALLOW)
    };
    struct sock_fprog program = { (unsigned short)(sizeof(filter)/sizeof(filter[0])), filter };
    return prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program);
}

int main(int argc, char **argv) {
    if (argc < 4) return 87;
    /* Keep the target from inspecting its launcher's private descriptors. */
    if (prctl(PR_SET_DUMPABLE, 0)) return 87;
    const char *epoch = getenv("CGF_RUN_ID");
    if (!epoch) return 87;
    uint64_t run_id = strtoull(epoch, NULL, 10);
    const char *target = argv[1], *input = argv[2];
    int use_stdin = argv[3][0] == '1';
    argv[3] = argv[1];
    pid_t parent = getpid();
    pid_t child = fork();
    if (child < 0) return 87;
    if (child == 0) {
        if (prctl(PR_SET_PDEATHSIG, SIGKILL) || getppid() != parent) _exit(87);
        int fd = open(use_stdin ? input : "/dev/null", O_RDONLY|O_CLOEXEC);
        if (fd < 0 || dup2(fd, STDIN_FILENO) < 0) _exit(87);
        if (fd != STDIN_FILENO) close(fd);
        if (getenv("CGF_NO_PROCESSES") && deny_descendant_processes()) _exit(87);
        execv(target, &argv[3]);
        _exit(87);
    }
    int status;
    while (waitpid(child, &status, 0) < 0) { if (errno != EINTR) return 87; }
    struct { uint32_t magic, abi; uint64_t run_id; int32_t status; uint32_t reserved; } packet = { 0x53574643, 1, run_id, status, 0 };
    _Static_assert(sizeof(packet) == 24, "status protocol layout");
    const unsigned char *p = (const unsigned char *)&packet;
    size_t left = sizeof(packet);
    while (left) {
        ssize_t n = write(STDIN_FILENO, p, left);
        if (n < 0) { if (errno == EINTR) continue; return 87; }
        if (!n) return 87;
        p += n; left -= (size_t)n;
    }
    return 0;
}
