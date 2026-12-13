"""Run Cargo in the source workspace with Bazel-built media libraries."""

def _cargo_impl(ctx):
    launcher = ctx.actions.declare_file(ctx.label.name)
    files = ctx.files.sdk + ctx.files.data
    command = "cargo"
    if ctx.file.runner:
        files.append(ctx.file.runner)
        command = 'python3 "$runfiles/%s"' % ctx.file.runner.short_path
        for f in ctx.files.data:
            command += ' "$runfiles/%s"' % f.short_path
    ctx.actions.expand_template(
        template = ctx.file._template,
        output = launcher,
        substitutions = {
            "@COMMAND@": command,
            "@SDK_PATHS@": " ".join([f.short_path for f in ctx.files.sdk]),
            "@WORKSPACE@": ctx.workspace_name,
        },
        is_executable = True,
    )
    return [DefaultInfo(
        executable = launcher,
        runfiles = ctx.runfiles(files = files + ctx.files.support),
    )]

cargo = rule(
    implementation = _cargo_impl,
    executable = True,
    attrs = {
        "runner": attr.label(allow_single_file = [".py"]),
        "support": attr.label_list(allow_files = True),
        "data": attr.label_list(allow_files = True),
        "sdk": attr.label(mandatory = True),
        "_template": attr.label(default = "//tools/bazel:cargo.sh.tpl", allow_single_file = True),
    },
)
