#!/usr/bin/env bash
set -euo pipefail
readline="$HOME/.cache/sushline/readline-oracle"
# Direct-library probe against the pinned history library: the
# fixtures mirror `history_expansion_answers_match_the_measured_c_library`
# and the quick-substitution suffix shape in
# `quick_substitution_processes_suffix_modifiers_and_further_expansion`,
# plus bounded lexical word cases for the five extended-glob-shaped
# prefixes `@(`, `!(`, `?(`, `+(`, `*(` and nested, quoted, escaped,
# command-substitution, process-substitution, and arithmetic
# controls. Each lexical case reports `history_tokenize` tokens,
# `history_arg_extract(1, 1, input)`, and `!!:1` expansion on the
# seeded entry, all as hex.
# The probe prints the 8.3 library's answer per fixture as a stable
# label, the `history_expand` return status and the output bytes in
# hex, so quoting and errors stay unambiguous. The artifact retains
# the measurement; exact checks below cover the direct expansion and
# bounded lexical cases paired with Rust regressions. The lexical
# cases test History word handling, not shell parsing or glob
# expansion; these are not Bash builtin or public C ABI claims.
cat > /tmp/history_expand_probe.c <<'PROBE'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <readline/history.h>

static void run(const char *label, const char *input) {
    clear_history();
    add_history("echo previous");
    add_history("echo a b");
    add_history("echo a b");
    char *in = strdup(input);
    if (in == NULL) {
        printf("%s: status=dup-failed output_hex=(null)\n", label);
        return;
    }
    char *output = NULL;
    int status = history_expand(in, &output);
    printf("%s: status=%d output_hex=", label, status);
    if (output != NULL) {
        for (const unsigned char *p = (const unsigned char *)output; *p; p++) {
            printf("%02x", *p);
        }
    } else {
        printf("(null)");
    }
    printf("\n");
    fflush(stdout);
    free(in);
    free(output);
}

static int inhibit_index_zero(char *input, int index) {
    (void)input;
    return index == 0;
}

static void run_inhibited(const char *label, const char *input) {
    history_inhibit_expansion_function = inhibit_index_zero;
    run(label, input);
    history_inhibit_expansion_function = NULL;
}

static void run_quote_state(const char *label, int quote_state) {
    history_quotes_inhibit_expansion = 1;
    history_quoting_state = quote_state;
    run(label, "!!");
    history_quotes_inhibit_expansion = 0;
    history_quoting_state = 0;
}

static void print_hex_bytes(const char *s) {
    if (s == NULL) {
        printf("(null)");
        return;
    }
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        printf("%02x", *p);
    }
}

/* Separate seed and restored policy keep this paired delimiter
   measurement isolated from the other expansion fixtures. */
static void run_word_delimiters(const char *label, char *delimiters) {
    char *saved = history_word_delimiters;
    if (delimiters != NULL) {
        history_word_delimiters = delimiters;
    }
    clear_history();
    add_history("echo alpha,beta gamma");
    char selector[] = "!!:2";
    char *output = NULL;
    int status = history_expand(selector, &output);
    printf("%s: status=%d output_hex=", label, status);
    print_hex_bytes(output);
    printf("\n");
    fflush(stdout);
    free(output);
    history_word_delimiters = saved;
}

/* Pair with Rust's newest-event lookup, not the position left by
   add_history. Reset the seed and restore policy for every call. */
static void run_search_delimiters(const char *label, const char *input,
                                  char *delimiters) {
    char *saved = history_search_delimiter_chars;
    history_search_delimiter_chars = delimiters;
    clear_history();
    add_history("foo wrong");
    add_history("foo.bar correct");
    add_history("foobar");
    add_history("foo.bar qux");
    if (!history_set_pos(history_length)) {
        fprintf(stderr, "%s: failed to position at history end\n", label);
        exit(EXIT_FAILURE);
    }
    char *in = strdup(input);
    if (in == NULL) {
        exit(EXIT_FAILURE);
    }
    char *output = NULL;
    int status = history_expand(in, &output);
    printf("%s: status=%d output_hex=", label, status);
    print_hex_bytes(output);
    printf("\n");
    fflush(stdout);
    free(in);
    free(output);
    history_search_delimiter_chars = saved;
}

/* Emit pinned GNU 8.3 lexical observations: tokenize, single-word
   extract, and word-selector expansion on the same seeded entry.
   Each sub-measurement resets the history first, so cases stay
   isolated. The surrounding CI step asserts the exact outputs
   against the matching Rust fixtures. This measures History word
   handling, not shell parsing or glob expansion. */
static void run_lexical(const char *label, const char *input) {
    clear_history();
    char **tokens = history_tokenize(input);
    printf("%s_tokenize:", label);
    if (tokens == NULL) {
        printf(" (null)\n");
    } else {
        int count = 0;
        while (tokens[count] != NULL) {
            count++;
        }
        printf(" count=%d", count);
        for (int i = 0; tokens[i] != NULL; i++) {
            printf(" [%d]=", i);
            print_hex_bytes(tokens[i]);
        }
        printf("\n");
        for (int i = 0; tokens[i] != NULL; i++) {
            free(tokens[i]);
        }
        free(tokens);
    }
    fflush(stdout);
    clear_history();
    char *word = history_arg_extract(1, 1, input);
    printf("%s_arg11_hex=", label);
    if (word != NULL) {
        print_hex_bytes(word);
        printf("\n");
        free(word);
    } else {
        printf("(null)\n");
    }
    fflush(stdout);
    clear_history();
    add_history(input);
    char *selector = strdup("!!:1");
    if (selector == NULL) {
        printf("%s_expand11: status=dup-failed output_hex=(null)\n", label);
        return;
    }
    char *expanded = NULL;
    int status = history_expand(selector, &expanded);
    printf("%s_expand11: status=%d output_hex=", label, status);
    if (expanded != NULL) {
        print_hex_bytes(expanded);
        printf("\n");
        free(expanded);
    } else {
        printf("(null)\n");
    }
    fflush(stdout);
    free(selector);
}

int main(void) {
    using_history();
    run("event_bang_bang", "!!");
    run_inhibited("inhibit_index_zero", "!!");
    run_inhibited("inhibit_index_one_control", "x!!");
    run_quote_state("quote_state_single", '\'');
    run_quote_state("quote_state_unquoted_control", 0);
    run_word_delimiters("word_delimiters_default_control", NULL);
    run_word_delimiters("word_delimiters_comma", " \t\n;&()|<>,");
    run_search_delimiters("search_delimiters_default_prefix", "!foo.bar", NULL);
    run_search_delimiters("search_delimiters_dot_prefix", "!foo.bar", ".");
    run_search_delimiters("search_delimiters_default_substring", "!?bar", NULL);
    run_search_delimiters("search_delimiters_dot_substring", "!?bar", ".");
    run("current_line", "printf !#");
    run("current_line_quote", "echo a b !#:q");
    run("current_line_word_zero", "echo a b !#:0");
    run("current_line_substitute", "echo a b !#:s/a/X/");
    run("current_line_last_word", "echo a b !#:$");
    run("last_word", "!$");
    run("word_zero", "!:0");
    run("head_modifier", "!!:h");
    run("tail_modifier", "!!:t");
    run("root_modifier", "!!:r");
    run("extension_modifier", "!!:e");
    run("quote_modifier", "!!:q");
    run("single_quote_context", "echo '!!");
    run("print_only_modifier", "!!:p");
    run("quote_each", "!!:x");
    run("substitute", "!!:s/b/B/");
    run("relative", "!-2");
    run("quick_suffix", "^a^A^ trailing");
    run("literal_caret_prefix", "echo ^a^b");
    run("unknown_modifier", "!!:u");
    run("missing_event", "!nonexistent");
    run_lexical("lex_at", "echo @(a b) z");
    run_lexical("lex_bang", "echo !(a b) z");
    run_lexical("lex_ques", "echo ?(a b) z");
    run_lexical("lex_plus", "echo +(a b) z");
    run_lexical("lex_star", "echo *(a b) z");
    run_lexical("lex_nested", "echo @((a b) c) z");
    run_lexical("lex_quoted", "echo '@(a b)' z");
    run_lexical("lex_escaped", "echo \\@(a b) z");
    run_lexical("lex_dollar_paren", "echo $(a b) z");
    run_lexical("lex_process_subst", "echo <(a b) z");
    run_lexical("lex_arith", "echo $((1 + 2)) z");
    return 0;
}
PROBE
# The probe calls the history library, which the release ships as
# its own library beside the readline one, so the link names it
# when the pinned build produced one, and the loader is asked
# which library answered the calls. The runpath is written as the
# older DT_RPATH, which a dependency inherits, so the pinned
# readline library's own history dependency is resolved inside
# the prefix and not from the image.
history_libraries=(-lreadline)
if [ -e "$readline/lib/libhistory.so" ]; then
  history_libraries+=(-lhistory)
fi
cc -o /tmp/history_expand_probe /tmp/history_expand_probe.c \
  -I"$readline/include" -L"$readline/lib" \
  -Wl,--no-as-needed -Wl,--disable-new-dtags -Wl,-rpath,"$readline/lib" \
  "${history_libraries[@]}"
# The probe has to link the pinned release, not the image's
# library, or the measurement repeats an observation made
# elsewhere. The loader's report has to name the pinned prefix
# for the libraries that carry the history code, and to name
# nothing else for them either, so a call answered by the image's
# history library stops the job.
loader_report=$(env -u SHELLOPTS ldd /tmp/history_expand_probe)
echo "$loader_report"
history_libraries_in_report=$(printf '%s\n' "$loader_report" | grep -E 'lib(readline|history)' || true)
if [ -z "$history_libraries_in_report" ]; then
  echo "the expansion probe loaded no readline or history library" >&2
  exit 1
fi
if printf '%s\n' "$history_libraries_in_report" | grep -v -F "$readline/lib/" > /dev/null; then
  echo "the expansion probe loaded a readline or history library outside the pinned prefix" >&2
  exit 1
fi
# Retain the complete measurement, then assert selected direct-
# library results paired with Rust history-expansion regressions.
# The quote-state rows were confirmed by pinned GNU History 8.3 CI;
# local 8.2 observations are directional, not compatibility evidence.
# The delimiter pair is asserted by pinned GNU History 8.3 CI; see
# COMPATIBILITY.md for the fixture publication. It covers only
# !!:2 on echo alpha,beta gamma with default/comma delimiters.
# The five current-line !# rows are also asserted by pinned GNU
# History 8.3 CI; local GNU 8.2 observations remain directional.
/tmp/history_expand_probe | tee /tmp/history_expand.out
while IFS= read -r expected; do
  grep -Fqx "$expected" /tmp/history_expand.out || {
    echo "pinned history expansion mismatch: $expected" >&2
    exit 1
  }
done <<'EXPECTED'
event_bang_bang: status=1 output_hex=6563686f20612062
inhibit_index_zero: status=0 output_hex=2121
inhibit_index_one_control: status=1 output_hex=786563686f20612062
quote_state_single: status=0 output_hex=2121
quote_state_unquoted_control: status=1 output_hex=6563686f20612062
word_delimiters_default_control: status=1 output_hex=67616d6d61
word_delimiters_comma: status=1 output_hex=2c
search_delimiters_default_prefix: status=1 output_hex=666f6f2e62617220717578
search_delimiters_dot_prefix: status=1 output_hex=666f6f2e626172207175782e626172
search_delimiters_default_substring: status=1 output_hex=666f6f2e62617220717578
search_delimiters_dot_substring: status=1 output_hex=666f6f2e62617220717578
current_line: status=1 output_hex=7072696e7466207072696e746620
current_line_quote: status=1 output_hex=6563686f2061206220276563686f206120622027
current_line_word_zero: status=1 output_hex=6563686f20612062206563686f
current_line_substitute: status=1 output_hex=6563686f20612062206563686f2058206220
current_line_last_word: status=1 output_hex=6563686f206120622062
last_word: status=1 output_hex=62
word_zero: status=1 output_hex=6563686f
head_modifier: status=1 output_hex=6563686f20612062
tail_modifier: status=1 output_hex=6563686f20612062
root_modifier: status=1 output_hex=6563686f20612062
extension_modifier: status=1 output_hex=6563686f20612062
quote_modifier: status=1 output_hex=276563686f2061206227
single_quote_context: status=1 output_hex=6563686f20276563686f20612062
print_only_modifier: status=2 output_hex=6563686f20612062
quote_each: status=1 output_hex=276563686f272027612720276227
substitute: status=1 output_hex=6563686f20612042
relative: status=1 output_hex=6563686f20612062
quick_suffix: status=1 output_hex=6563686f2041206220747261696c696e67
literal_caret_prefix: status=0 output_hex=6563686f205e615e62
unknown_modifier: status=-1 output_hex=753a20756e7265636f676e697a656420686973746f7279206d6f646966696572
missing_event: status=-1 output_hex=216e6f6e6578697374656e743a206576656e74206e6f7420666f756e64
lex_at_tokenize: count=3 [0]=6563686f [1]=402861206229 [2]=7a
lex_at_arg11_hex=402861206229
lex_at_expand11: status=1 output_hex=402861206229
lex_bang_tokenize: count=3 [0]=6563686f [1]=212861206229 [2]=7a
lex_bang_arg11_hex=212861206229
lex_bang_expand11: status=1 output_hex=212861206229
lex_ques_tokenize: count=3 [0]=6563686f [1]=3f2861206229 [2]=7a
lex_ques_arg11_hex=3f2861206229
lex_ques_expand11: status=1 output_hex=3f2861206229
lex_plus_tokenize: count=3 [0]=6563686f [1]=2b2861206229 [2]=7a
lex_plus_arg11_hex=2b2861206229
lex_plus_expand11: status=1 output_hex=2b2861206229
lex_star_tokenize: count=3 [0]=6563686f [1]=2a2861206229 [2]=7a
lex_star_arg11_hex=2a2861206229
lex_star_expand11: status=1 output_hex=2a2861206229
lex_nested_tokenize: count=3 [0]=6563686f [1]=40282861206229206329 [2]=7a
lex_nested_arg11_hex=40282861206229206329
lex_nested_expand11: status=1 output_hex=40282861206229206329
lex_quoted_tokenize: count=3 [0]=6563686f [1]=2740286120622927 [2]=7a
lex_quoted_arg11_hex=2740286120622927
lex_quoted_expand11: status=1 output_hex=2740286120622927
lex_escaped_tokenize: count=7 [0]=6563686f [1]=5c40 [2]=28 [3]=61 [4]=62 [5]=29 [6]=7a
lex_escaped_arg11_hex=5c40
lex_escaped_expand11: status=1 output_hex=5c40
lex_dollar_paren_tokenize: count=3 [0]=6563686f [1]=242861206229 [2]=7a
lex_dollar_paren_arg11_hex=242861206229
lex_dollar_paren_expand11: status=1 output_hex=242861206229
lex_process_subst_tokenize: count=3 [0]=6563686f [1]=3c2861206229 [2]=7a
lex_process_subst_arg11_hex=3c2861206229
lex_process_subst_expand11: status=1 output_hex=3c2861206229
lex_arith_tokenize: count=3 [0]=6563686f [1]=24282831202b20322929 [2]=7a
lex_arith_arg11_hex=24282831202b20322929
lex_arith_expand11: status=1 output_hex=24282831202b20322929
EXPECTED
