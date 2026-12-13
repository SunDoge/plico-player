#include <stdio.h>
#include <libavcodec/avcodec.h>
#include <libplacebo/config.h>
#include <lua.h>
#include <lauxlib.h>

int main(int argc, char **argv) {
    if (argc != 2)
        return 2;
    lua_State *vm = luaL_newstate();
    if (!vm)
        return 2;
    if (luaL_loadfile(vm, argv[1]) || lua_pcall(vm, 0, 1, 0)) {
        fprintf(stderr, "%s\n", lua_tostring(vm, -1));
        lua_close(vm);
        return 1;
    }
    const char *name = lua_tostring(vm, -1);
    const AVCodec *codec = name ? avcodec_find_decoder_by_name(name) : NULL;
    if (codec)
        printf("%s selected %s, FFmpeg %s, libplacebo %s\n",
               LUA_RELEASE, codec->name, av_version_info(), pl_version());
    lua_close(vm);
    return codec ? 0 : 1;
}
