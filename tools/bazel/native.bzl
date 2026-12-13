"""One cached installation tree per foreign build."""

def _native_impl(ctx):
    out = ctx.actions.declare_directory(ctx.label.name + "-sdk")
    ctx.actions.run(
        executable = "/bin/bash",
        arguments = [ctx.file.script.path, out.path] + ctx.attr.options + [f.path for f in ctx.files.srcs],
        inputs = ctx.files.srcs + [ctx.file.script],
        outputs = [out],
        use_default_shell_env = True,
        mnemonic = "NativeSDK",
        progress_message = "Building %{label}",
    )
    return [DefaultInfo(files = depset([out]))]

native_sdk = rule(
    implementation = _native_impl,
    attrs = {
        "script": attr.label(allow_single_file = True, mandatory = True),
        "srcs": attr.label_list(allow_files = True),
        "options": attr.string_list(),
    },
)
