#!/usr/bin/env bash
set -euo pipefail
# The compatibility row's output-stream claim rests on a Readline
# observation on the 8.2 release. This probe repeats it against the
# library the runner image installed and checks it, so the claim is
# verified in CI without a C fixture in the repository. That
# library is not the one the oracle host loads: the host carries
# the pinned release, and the row's claim is the one that was
# measured on the image's release.
sudo apt-get update || true
sudo apt-get install -y libreadline-dev
# The probe writes its report and its captured streams under the
# prefix it is given, so the same program runs against the
# image's library and against the pinned one.
cat > /tmp/readline_probe.c <<'PROBE'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern char *readline(const char *);
extern int rl_readline_version;

int main(int argc, char **argv) {
    const char *prefix = argc > 1 ? argv[1] : "/tmp/readline_probe";
    char report_path[512];
    char out_path[512];
    char err_path[512];
    snprintf(report_path, sizeof report_path, "%s.report", prefix);
    snprintf(out_path, sizeof out_path, "%s.out", prefix);
    snprintf(err_path, sizeof err_path, "%s.err", prefix);
    FILE *report = fopen(report_path, "w");
    if (!report) {
        return 1;
    }
    setvbuf(report, NULL, _IONBF, 0);
    fprintf(report, "readline_release=%d.%d\n", rl_readline_version >> 8,
            rl_readline_version & 0xff);
    freopen(out_path, "w", stdout);
    freopen(err_path, "w", stderr);
    char *line = readline("probe> ");
    free(line);
    fflush(stdout);
    fflush(stderr);
    char buffer[512];
    size_t read = 0;
    FILE *out = fopen(out_path, "r");
    if (out) {
        read = fread(buffer, 1, sizeof(buffer) - 1, out);
        fclose(out);
    }
    buffer[read] = '\0';
    fprintf(report, "prompt_in_stdout=%d\n", strstr(buffer, "probe>") != NULL);
    fclose(report);
    return 0;
}
PROBE
cc -o /tmp/readline_probe_image /tmp/readline_probe.c -lreadline
echo "" | /tmp/readline_probe_image /tmp/readline_probe_image || true
cat /tmp/readline_probe_image.report
version=$(dpkg-query -W -f='${Version}' libreadline-dev)
echo "readline_package_version=$version"
# The library the probe links is the image's own library, the one
# the claim was measured on; the oracle host loads the pinned
# release, and the oracle suite names the release it carries.
release=$(sed -n 's/^readline_release=//p' /tmp/readline_probe_image.report)
echo "readline_release=$release"
case "$release" in
  8.2)
    # The claim, on the release it was observed on: the library
    # writes its prompt to standard output.
    grep -qx 'prompt_in_stdout=1' /tmp/readline_probe_image.report
    ;;
  *)
    # Another release is an observation, not a check of the claim.
    cat /tmp/readline_probe_image.report
    echo "::warning::the runner image's Readline is $release; the compatibility row's claim was observed on 8.2"
    ;;
esac
