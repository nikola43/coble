// What an emulator of x86-64 gets wrong first. test/amd64.sh compiles and runs this in an amd64 container.
#define _GNU_SOURCE
#include <dirent.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>

// 1. Go preempts a goroutine with a signal: the handler makes it look as if the interrupted code had
// called a function. That function saves and restores everything, so the code must not notice, wherever
// the signal lands: between flags and their use, in a locked add, in `rep movsb`, around calls.
extern char lo[], hi[];
extern uint64_t mix(uint64_t n, uint64_t *mem), sse(uint64_t n, double *mem), calls(uint64_t n), strs(uint64_t n, char *mem);
extern void inject(void);
asm(R"(
.text
lo:
mix:    push %rbx
        xor %eax, %eax
        mov $1, %ebx
1:      add %rdi, %rax
        adc $3, %rbx
        inc %rbx
        rol $5, %rax
        xor %rbx, %rax
        addq $7, (%rsi)
        lock incq 8(%rsi)
        xadd %rax, 16(%rsi)
        push %rax
        pop %rcx
        sub %rcx, %rbx
        sbb $0, %rax
        mul %rbx
        dec %rdi
        jnz 1b
        xor (%rsi), %rax
        add 8(%rsi), %rax
        xor 16(%rsi), %rax
        pop %rbx
        ret
sse:    pxor %xmm3, %xmm3
        movsd (%rsi), %xmm0
        movsd 8(%rsi), %xmm1
        movups (%rsi), %xmm2
1:      addsd %xmm1, %xmm0
        mulsd 16(%rsi), %xmm0
        paddq %xmm2, %xmm3
        pxor %xmm3, %xmm2
        movups %xmm2, 32(%rsi)
        movsd %xmm0, (%rsi)
        dec %rdi
        jnz 1b
        movq %xmm0, %rax
        movq %xmm3, %rcx
        xor %rcx, %rax
        xor 32(%rsi), %rax
        ret
calls:  push %rbp
        mov %rsp, %rbp
        xor %eax, %eax
1:      call 2f
        dec %rdi
        jnz 1b
        pop %rbp
        ret
2:      push %rdi
        add (%rsp), %rax
        call 3f
        pop %rdi
        ret
3:      rol $3, %rax
        inc %rax
        ret
strs:   mov %rsi, %r8
        mov %rdi, %r9
        xor %eax, %eax
1:      lea 64(%r8), %rdi
        mov %r8, %rsi
        mov $64, %ecx
        rep movsb
        mov %r8, %rdi
        mov $8, %ecx
        add 72(%r8), %rax
        rep stosq
        dec %r9
        jnz 1b
        ret
hi:
inject: push %rbp
        mov %rsp, %rbp
        pushfq
        push %rax
        push %rcx
        push %rdx
        push %rbx
        push %rsi
        push %rdi
        push %r8
        push %r9
        sub $64, %rsp
        movups %xmm0, (%rsp)
        movups %xmm1, 16(%rsp)
        movups %xmm2, 32(%rsp)
        movups %xmm3, 48(%rsp)
        mov $0x5555555555555555, %rax
        mov %rax, %rcx
        mov %rax, %rdx
        mov %rax, %rbx
        mov %rax, %rsi
        mov %rax, %rdi
        mov %rax, %r8
        mov %rax, %r9
        movq %rax, %xmm0
        movq %rax, %xmm1
        movq %rax, %xmm2
        movq %rax, %xmm3
        movups 48(%rsp), %xmm3
        movups 32(%rsp), %xmm2
        movups 16(%rsp), %xmm1
        movups (%rsp), %xmm0
        add $64, %rsp
        pop %r9
        pop %r8
        pop %rdi
        pop %rsi
        pop %rbx
        pop %rdx
        pop %rcx
        pop %rax
        popfq
        pop %rbp
        ret
)");

static volatile int stop, go;
static volatile unsigned long seen, injected;
static pthread_t worker;

static void preempt(int s, siginfo_t *i, void *context) {
  greg_t *reg = ((ucontext_t *)context)->uc_mcontext.gregs;
  seen++;
  if (reg[REG_RIP] < (greg_t)lo || reg[REG_RIP] >= (greg_t)hi) return;
  reg[REG_RSP] -= 8; // the code above keeps nothing below its stack pointer
  *(greg_t *)reg[REG_RSP] = reg[REG_RIP];
  reg[REG_RIP] = (greg_t)inject;
  injected++;
}

static void pause_up_to(unsigned *seed, int n) {
  for (volatile int i = rand_r(seed) % n; i > 0; i--) {}
}

static void *preempter(void *unused) {
  unsigned seed = 1;
  while (!stop) {
    unsigned long before = seen;
    pthread_kill(worker, SIGURG);
    while (seen == before && !stop) {}
    pause_up_to(&seed, 2000);
  }
  return 0;
}

static uint64_t run(int which) {
  uint64_t m[32], n = 20000;
  double d[8] = {1.5, 0.25, 0.99};
  memset(m, 7, sizeof m);
  return which == 0 ? mix(n, m) : which == 1 ? sse(n, d) : which == 2 ? calls(n) : strs(n, (char *)m);
}

static int preemption(int seconds) {
  static char stack[1 << 16];
  uint64_t want[4];
  int wrong = 0;
  for (int i = 0; i < 4; i++) want[i] = run(i);
  sigaltstack(&(stack_t){.ss_sp = stack, .ss_size = sizeof stack}, 0);
  struct sigaction sa = {.sa_sigaction = preempt, .sa_flags = SA_SIGINFO | SA_RESTART | SA_ONSTACK};
  sigfillset(&sa.sa_mask);
  sigaction(SIGURG, &sa, 0);
  pthread_t t;
  pthread_create(&t, 0, preempter, 0);
  for (time_t end = time(0) + seconds; time(0) < end;)
    for (int i = 0; i < 4; i++) wrong += run(i) != want[i];
  stop = 1;
  pthread_join(t, 0);
  printf("preemption: %d wrong results, %s\n", wrong, injected > 1000 ? "often enough" : "too few signals");
  return wrong || injected <= 1000;
}

// 2. A signal that arrives around the start of a blocking call ends it at once, not when the call is over.
static int ends[2];

static double now(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec + t.tv_nsec / 1e9;
}

static void count(int s) { seen++; }

static void *waker(void *unused) {
  unsigned seed = 1;
  while (!stop) {
    while (!go && !stop) {}
    go = 0;
    pause_up_to(&seed, 3000);
    unsigned long before = seen;
    double t = now();
    pthread_kill(worker, SIGUSR1);
    while (seen == before && !stop)
      if (now() - t > 1) {
        puts("blocking calls: a signal had to wait");
        exit(1);
      }
    write(ends[1], "x", 1); // only now may the call end
  }
  return 0;
}

static int blocking_calls(void) {
  int failed = 0;
  char c;
  sigaction(SIGUSR1, &(struct sigaction){.sa_handler = count, .sa_flags = SA_RESTART}, 0);
  pipe(ends);
  stop = 0;
  pthread_t t;
  pthread_create(&t, 0, waker, 0);
  for (int i = 0; i < 20000; i++) {
    go = 1;
    for (volatile int k = 0; k < i % 200; k++) {}
    failed += read(ends[0], &c, 1) != 1;
  }
  stop = 1;
  pthread_join(t, 0);
  printf("blocking calls: %d failed, no signal late\n", failed);
  return failed;
}

// 3. x86 shows two writes to every other processor in the order they were made. Arm doesn't by itself.
static struct {
  _Alignas(128) volatile unsigned data;
  _Alignas(128) volatile unsigned flag;
} shared;

static void *writer(void *unused) {
  for (unsigned i = 1; i < 100000000 && !stop; i++) {
    shared.data = i;
    shared.flag = i;
  }
  stop = 1;
  return 0;
}

static int memory_order(void) {
  unsigned long swapped = 0;
  stop = 0;
  pthread_t t;
  pthread_create(&t, 0, writer, 0);
  while (!stop) {
    unsigned flag = shared.flag, data = shared.data;
    swapped += data < flag;
  }
  pthread_join(t, 0);
  printf("memory order: %lu writes seen in the wrong order\n", swapped);
  return swapped != 0;
}

// 4. Memory mapped twice, once to write code and once to run it, as .NET does: no old code may run.
static int put_and_run(char *write_to, char *run_at, int number) {
  memcpy(write_to, "\xb8\0\0\0\0\xc3", 6); // mov eax, number; ret
  memcpy(write_to + 1, &number, 4);
  return ((int (*)(void))run_at)() != number;
}

static int two_views(void) {
  enum { PAGE = 4096, RW = PROT_READ | PROT_WRITE };
  int fd = memfd_create("code", 0), wrong = 0;
  ftruncate(fd, 4 * PAGE);
  char *run = mmap(0, 4 * PAGE, PROT_READ | PROT_EXEC, MAP_SHARED, fd, 0);
  for (int i = 0; i < 100; i++) { // a new view for each function
    char *view = mmap(0, PAGE, RW, MAP_SHARED, fd, 0);
    wrong += put_and_run(view, run, i);
    munmap(view, PAGE);
  }
  char *view = mmap(0, 4 * PAGE, RW, MAP_SHARED, fd, 0);
  for (int i = 0; i < 100; i++) { // a view that is writable for a moment only
    mprotect(view, PAGE, RW);
    wrong += put_and_run(view, run, i);
    mprotect(view, PAGE, PROT_READ);
    wrong += put_and_run(view + 3 * PAGE, run + 3 * PAGE, i);
    mprotect(view, 2 * PAGE, RW); // the end of this range is in the middle of a mapping
    wrong += put_and_run(view + 3 * PAGE, run + 3 * PAGE, -i);
  }
  printf("code with two views: %d wrong results\n", wrong);
  return wrong;
}

// 5. The folder call that old programs use (MySQL 5.7): names of every length, and their types.
static int old_folder_call(void) {
  struct { unsigned long inode, next; unsigned short size; char name[]; } *entry;
  char folder[] = "/tmp/folderXXXXXX", buffer[600], name[64];
  int wrong = 0, found = 0;
  chdir(mkdtemp(folder));
  for (int i = 1; i <= 60; i++) {
    memset(name, 'a', i);
    name[i] = 0;
    close(creat(name, 0644));
  }
  int fd = open(".", O_RDONLY);
  for (int size; (size = syscall(SYS_getdents, fd, buffer, sizeof buffer)) > 0;)
    for (int at = 0; at < size; at += entry->size) {
      entry = (void *)(buffer + at);
      int length = strlen(entry->name), type = entry->name[entry->size - 19];
      if (entry->size != (length + 20 + 7) / 8 * 8) {
        printf("old folder call: a record of %d bytes for a name of %d\n", entry->size, length);
        return 1;
      }
      if (entry->name[0] == '.') continue;
      found++;
      wrong += type != DT_REG || access(entry->name, F_OK);
    }
  printf("old folder call: %d of 60 files, %d wrong\n", found, wrong);
  return wrong || found != 60;
}

int main(void) {
  worker = pthread_self();
  setvbuf(stdout, 0, _IOLBF, 0);
  return preemption(5) | blocking_calls() | memory_order() | two_views() | old_folder_call();
}
