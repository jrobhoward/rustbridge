-module(rustbridge_plugin_SUITE).
-include_lib("common_test/include/ct.hrl").
-include("rustbridge.hrl").

%% CT callbacks
-export([
    all/0,
    init_per_suite/1,
    end_per_suite/1,
    init_per_testcase/2,
    end_per_testcase/2
]).

%% Test cases
-export([
    plugin___default_config___is_active/1,
    start___non_ascii_string_path___is_active/1,
    stop___slow_call_and_full_pipe___returns_at_once/1,
    stop___slow_call___driver_exits_without_waiting_for_it/1,
    call___echo_message___returns_response/1,
    call___greet___returns_greeting/1,
    call___user_create___returns_user_id/1,
    call___math_add___returns_sum/1,
    call___unknown_type___returns_error_code_6/1,
    call___type_tag_with_nul___returns_error/1,
    call___handler_panics___returns_error_code_11_and_plugin_failed/1,
    call___iodata_request___returns_response/1,
    call___invalid_utf8_request___returns_error_and_server_survives/1,
    call___unparseable_command___returns_protocol_error/1,
    call___times_out___next_caller_gets_own_reply/1,
    call_raw___small_request___returns_response_bytes/1,
    get_state___after_load___returns_active/1,
    get_rejected_count___default_config___returns_zero/1,
    shutdown___explicit___later_queries_return_not_loaded/1,
    set_log_level___changes_level___returns_ok/1,
    concurrent_calls___multiple_processes___all_succeed/1,
    log_callback___receives_log_messages/1,
    load_bundle___hello_plugin___is_active/1,
    load_bundle___no_trusted_key___returns_error/1,
    load_bundle___slh_dsa_trusted_key___passes_signature_checks/1,
    load_bundle___other_slh_dsa_key___returns_verification_error/1,
    load_bundle___slh_dsa_only_bundle_with_ed25519_key___returns_error/1,
    load_bundle___embedded_keys___passes_signature_checks/1
]).

%% Keys of the shared signed test bundles in crates/rustbridge-bundle/testdata.
-define(ED25519_KEY, <<"RWRyYnRlc3RJRMolIhMxxYHsowp+ofeeGRnYpnEKAgmjtHLEz8iuPnHn">>).
-define(SLH_DSA_KEY, <<"U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftj">>).
-define(OTHER_SLH_DSA_KEY, <<"U0xyYnRlc3RJRHcMxiOpAKe/7Ux++An43ReJCLHOvc+d7GxCVIekaftk">>).

%% Note: rejected_request_count stress test is not applicable to the Erlang
%% consumer. The Port-based architecture serializes all calls through a
%% gen_server, so the plugin never sees concurrent requests and the
%% concurrency limit cannot be exceeded from a single plugin instance.

all() ->
    [
        plugin___default_config___is_active,
        start___non_ascii_string_path___is_active,
        stop___slow_call_and_full_pipe___returns_at_once,
        stop___slow_call___driver_exits_without_waiting_for_it,
        call___echo_message___returns_response,
        call___greet___returns_greeting,
        call___user_create___returns_user_id,
        call___math_add___returns_sum,
        call___unknown_type___returns_error_code_6,
        call___type_tag_with_nul___returns_error,
        call___handler_panics___returns_error_code_11_and_plugin_failed,
        call___iodata_request___returns_response,
        call___invalid_utf8_request___returns_error_and_server_survives,
        call___unparseable_command___returns_protocol_error,
        call___times_out___next_caller_gets_own_reply,
        call_raw___small_request___returns_response_bytes,
        get_state___after_load___returns_active,
        get_rejected_count___default_config___returns_zero,
        shutdown___explicit___later_queries_return_not_loaded,
        set_log_level___changes_level___returns_ok,
        concurrent_calls___multiple_processes___all_succeed,
        log_callback___receives_log_messages,
        load_bundle___hello_plugin___is_active,
        load_bundle___no_trusted_key___returns_error,
        load_bundle___slh_dsa_trusted_key___passes_signature_checks,
        load_bundle___other_slh_dsa_key___returns_verification_error,
        load_bundle___slh_dsa_only_bundle_with_ed25519_key___returns_error,
        load_bundle___embedded_keys___passes_signature_checks
    ].

init_per_suite(Config) ->
    %% Navigate from priv_dir to the workspace root.
    %% code:priv_dir(rustbridge) under rebar3 test profile resolves to
    %% <workspace>/rustbridge-erlang/_build/test/lib/rustbridge/priv
    %% or the real priv/ directory. Either way, the workspace root is the
    %% parent of the rustbridge-erlang/ directory.
    PrivDir = code:priv_dir(rustbridge),
    RebarProjectRoot = find_rebar_root(PrivDir),
    WorkspaceRoot = filename:dirname(RebarProjectRoot),

    LibName =
        case os:type() of
            {unix, darwin} -> "libhello_plugin.dylib";
            {unix, _} -> "libhello_plugin.so";
            {win32, _} -> "hello_plugin.dll"
        end,
    LibPath = filename:join([WorkspaceRoot, "target", "release", LibName]),

    case filelib:is_file(LibPath) of
        true ->
            BundlePath = filename:join(?config(priv_dir, Config), "hello-plugin.rbp"),
            ok = write_bundle(BundlePath, LibPath),
            TestData = filename:join([WorkspaceRoot, "crates", "rustbridge-bundle", "testdata"]),
            [{lib_path, LibPath}, {bundle_path, BundlePath}, {testdata, TestData} | Config];
        false ->
            {skip, {hello_plugin_not_found, LibPath}}
    end.

%% Write an unsigned bundle. It has the same library for every platform, so that this does not
%% have to find out the current one.
write_bundle(BundlePath, LibPath) ->
    {ok, Lib} = file:read_file(LibPath),
    LibEntry = "lib/" ++ filename:basename(LibPath),
    Checksum = binary:encode_hex(crypto:hash(sha256, Lib), lowercase),
    Release = #{
        library => list_to_binary(LibEntry), checksum => <<"sha256:", Checksum/binary>>
    },
    Platforms = [
        <<"linux-x86_64">>,
        <<"linux-aarch64">>,
        <<"darwin-x86_64">>,
        <<"darwin-aarch64">>,
        <<"windows-x86_64">>,
        <<"windows-aarch64">>,
        <<"freebsd-x86_64">>
    ],
    Manifest = #{
        bundle_version => <<"1.0">>,
        plugin => #{name => <<"hello-plugin">>, version => <<"1.0.0">>},
        platforms => #{P => #{variants => #{release => Release}} || P <- Platforms}
    },
    Files = [{"manifest.json", iolist_to_binary(json:encode(Manifest))}, {LibEntry, Lib}],
    {ok, _} = zip:create(BundlePath, Files),
    ok.

%% Walk up the directory tree until we find rebar.config.
find_rebar_root(Dir) ->
    case filelib:is_file(filename:join(Dir, "rebar.config")) of
        true ->
            Dir;
        false ->
            Parent = filename:dirname(Dir),
            case Parent of
                Dir -> error({rebar_config_not_found, Dir});
                _ -> find_rebar_root(Parent)
            end
    end.

end_per_suite(_Config) ->
    ok.

init_per_testcase(load_bundle___hello_plugin___is_active, Config) ->
    {ok, Pid} = rustbridge_plugin:start_link_bundle(
        ?config(bundle_path, Config), #{}, #{verify_signatures => false}
    ),
    [{plugin, Pid} | Config];
init_per_testcase(log_callback___receives_log_messages, Config) ->
    %% Special setup: start plugin with a custom log handler
    LibPath = ?config(lib_path, Config),
    Self = self(),
    LogHandler = fun(#log_entry{level = Level, target = Target, message = Msg}) ->
        Self ! {log, Level, Target, Msg},
        ok
    end,
    PluginConfig = #{<<"log_level">> => <<"trace">>},
    {ok, Pid} = rustbridge_plugin:start_link(
        test_log_plugin,
        LibPath,
        PluginConfig,
        #{log_handler => LogHandler}
    ),
    [{plugin, Pid} | Config];
init_per_testcase(TestCase, Config) when
    TestCase =:= stop___slow_call_and_full_pipe___returns_at_once;
    TestCase =:= stop___slow_call___driver_exits_without_waiting_for_it
->
    LibPath = ?config(lib_path, Config),
    {ok, Pid} = rustbridge_plugin:start_link(LibPath, #{<<"shutdown_timeout_ms">> => 200}),
    [{plugin, Pid} | Config];
init_per_testcase(_TestCase, Config) ->
    LibPath = ?config(lib_path, Config),
    {ok, Pid} = rustbridge_plugin:start_link(LibPath, #{}),
    [{plugin, Pid} | Config].

end_per_testcase(_TestCase, Config) ->
    Plugin = ?config(plugin, Config),
    case is_process_alive(Plugin) of
        true -> rustbridge_plugin:stop(Plugin);
        false -> ok
    end,
    ok.

%% ---------------------------------------------------------------------------
%% Test cases
%% ---------------------------------------------------------------------------

plugin___default_config___is_active(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, State} = rustbridge_plugin:get_state(Plugin),

    active = State.

start___non_ascii_string_path___is_active(Config) ->
    LibPath = ?config(lib_path, Config),
    %% Letters in Latin-1, and beyond it
    Dir = filename:join(?config(priv_dir, Config), "gr\x{f6}\x{df}e-\x{142}\x{f3}d\x{17a}"),
    Path = filename:join(Dir, filename:basename(LibPath)),
    case file:native_name_encoding() of
        utf8 ->
            ok = filelib:ensure_dir(Path),
            {ok, _} = file:copy(LibPath, Path),

            {ok, Plugin} = rustbridge_plugin:start_link(Path, #{}),

            {ok, active} = rustbridge_plugin:get_state(Plugin),
            ok = rustbridge_plugin:stop(Plugin);
        latin1 ->
            {skip, file_names_are_not_unicode}
    end.

stop___slow_call_and_full_pipe___returns_at_once(Config) ->
    Plugin = ?config(plugin, Config),
    OsPid = driver_os_pid(Plugin),
    start_slow_call(Plugin, 3000),
    %% More than fits in a pipe
    Large = json:encode(#{<<"message">> => binary:copy(<<"x">>, 1000000)}),
    spawn(fun() -> catch rustbridge_plugin:call(Plugin, <<"echo">>, Large) end),
    timer:sleep(100),

    {Micros, ok} = timer:tc(fun() -> rustbridge_plugin:stop(Plugin) end),

    true = Micros < 1000000,
    ok = wait_for_exit(OsPid, 5000).

stop___slow_call___driver_exits_without_waiting_for_it(Config) ->
    Plugin = ?config(plugin, Config),
    OsPid = driver_os_pid(Plugin),
    start_slow_call(Plugin, 20000),
    true = os_process_exists(OsPid),

    ok = rustbridge_plugin:stop(Plugin),

    ok = wait_for_exit(OsPid, 5000).

call___echo_message___returns_response(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, Response} = rustbridge_plugin:call(
        Plugin, <<"echo">>, <<"{\"message\": \"Hello from Erlang!\"}">>
    ),

    Map = json:decode(Response),
    <<"Hello from Erlang!">> = maps:get(<<"message">>, Map),
    18 = maps:get(<<"length">>, Map).

call___greet___returns_greeting(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, Response} = rustbridge_plugin:call(Plugin, <<"greet">>, <<"{\"name\": \"Erlang\"}">>),

    Map = json:decode(Response),
    Greeting = maps:get(<<"greeting">>, Map),
    true = is_binary(Greeting),
    {match, _} = re:run(Greeting, <<"Erlang">>).

call___user_create___returns_user_id(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, Response} = rustbridge_plugin:call(
        Plugin,
        <<"user.create">>,
        <<"{\"username\": \"erlang_user\", \"email\": \"erl@example.com\"}">>
    ),

    Map = json:decode(Response),
    UserId = maps:get(<<"user_id">>, Map),
    true = is_binary(UserId),
    true = is_binary(maps:get(<<"created_at">>, Map)).

call___math_add___returns_sum(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, Response} = rustbridge_plugin:call(Plugin, <<"math.add">>, <<"{\"a\": 10, \"b\": 32}">>),

    Map = json:decode(Response),
    42 = maps:get(<<"result">>, Map).

call___unknown_type___returns_error_code_6(Config) ->
    Plugin = ?config(plugin, Config),

    {error, {6, _Message}} = rustbridge_plugin:call(Plugin, <<"nonexistent">>, <<"{}">>, 10000).

call___type_tag_with_nul___returns_error(Config) ->
    Plugin = ?config(plugin, Config),

    {error, _} = rustbridge_plugin:call(
        Plugin, <<"echo\0.admin">>, <<"{\"message\": \"x\"}">>, 10000
    ).

call___handler_panics___returns_error_code_11_and_plugin_failed(Config) ->
    Plugin = ?config(plugin, Config),

    {error, {11, _Message}} = rustbridge_plugin:call(Plugin, <<"test.panic">>, <<"{}">>, 10000),

    {ok, failed} = rustbridge_plugin:get_state(Plugin).

call___iodata_request___returns_response(Config) ->
    Plugin = ?config(plugin, Config),
    Request = json:encode(#{<<"message">> => <<"from iodata">>}),

    {ok, Response} = rustbridge_plugin:call(Plugin, <<"echo">>, Request, 10000),

    Map = json:decode(Response),
    <<"from iodata">> = maps:get(<<"message">>, Map).

call___invalid_utf8_request___returns_error_and_server_survives(Config) ->
    Plugin = ?config(plugin, Config),
    Request = <<"{\"message\": \"", 255, "\"}">>,

    {error, {200, _Message}} = rustbridge_plugin:call(Plugin, <<"echo">>, Request, 10000),

    {ok, active} = rustbridge_plugin:get_state(Plugin).

call___unparseable_command___returns_protocol_error(Config) ->
    Plugin = ?config(plugin, Config),

    {error, {200, _Message}} = rustbridge_plugin:call_raw(Plugin, 16#1_0000_0000, <<>>, 10000).

call___times_out___next_caller_gets_own_reply(Config) ->
    Plugin = ?config(plugin, Config),

    {'EXIT', {timeout, _}} =
        (catch rustbridge_plugin:call(Plugin, <<"test.sleep">>, <<"{\"duration_ms\": 300}">>, 50)),

    {ok, Response} = rustbridge_plugin:call(
        Plugin, <<"echo">>, <<"{\"message\": \"second\"}">>, 10000
    ),

    Map = json:decode(Response),
    <<"second">> = maps:get(<<"message">>, Map).

call_raw___small_request___returns_response_bytes(Config) ->
    Plugin = ?config(plugin, Config),
    Key = <<"bench_key">>,
    Request =
        <<1:8, 0:24, Key/binary, 0:((64 - byte_size(Key)) * 8), (byte_size(Key)):32/native,
            1:32/native>>,

    {ok, Response} = rustbridge_plugin:call_raw(Plugin, 1, Request, 10000),

    <<1:8, _:24, Value:64/binary, ValueLen:32/native, 3600:32/native, 1:8, _/binary>> = Response,
    <<"value_for_bench_key">> = binary:part(Value, 0, ValueLen).

get_state___after_load___returns_active(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, active} = rustbridge_plugin:get_state(Plugin).

get_rejected_count___default_config___returns_zero(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, Count} = rustbridge_plugin:get_rejected_count(Plugin),

    0 = Count.

shutdown___explicit___later_queries_return_not_loaded(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, active} = rustbridge_plugin:get_state(Plugin),

    ok = rustbridge_plugin:shutdown(Plugin),

    {error, {201, _Message}} = rustbridge_plugin:get_state(Plugin).

set_log_level___changes_level___returns_ok(Config) ->
    Plugin = ?config(plugin, Config),

    ok = rustbridge_plugin:set_log_level(Plugin, debug).

concurrent_calls___multiple_processes___all_succeed(Config) ->
    Plugin = ?config(plugin, Config),
    Self = self(),
    NumProcs = 10,

    Pids = [
        spawn_link(fun() ->
            Result = rustbridge_plugin:call(
                Plugin,
                <<"echo">>,
                <<"{\"message\": \"concurrent\"}">>,
                10000
            ),
            Self ! {done, self(), Result}
        end)
     || _ <- lists:seq(1, NumProcs)
    ],

    Results = [
        receive
            {done, Pid, R} -> R
        after 15000 -> timeout
        end
     || Pid <- Pids
    ],

    lists:foreach(
        fun(Result) ->
            {ok, _} = Result
        end,
        Results
    ).

log_callback___receives_log_messages(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, _} = rustbridge_plugin:call(
        Plugin, <<"echo">>, <<"{\"message\": \"trigger log\"}">>, 10000
    ),

    receive
        {log, debug, _Target, <<"Handling echo request", _/binary>>} -> ok
    after 5000 ->
        ct:fail(no_echo_log_message_received)
    end.

load_bundle___hello_plugin___is_active(Config) ->
    Plugin = ?config(plugin, Config),

    {ok, active} = rustbridge_plugin:get_state(Plugin),

    %% Verify we can make calls through the bundle-loaded plugin
    {ok, Response} = rustbridge_plugin:call(
        Plugin, <<"echo">>, <<"{\"message\": \"from bundle\"}">>, 10000
    ),

    Map = json:decode(Response),
    <<"from bundle">> = maps:get(<<"message">>, Map).

load_bundle___no_trusted_key___returns_error(_Config) ->
    process_flag(trap_exit, true),

    {error, Reason} = rustbridge_plugin:start_link_bundle("plugin.rbp", #{}, #{}),

    {204, _Message} = Reason.

%% The shared signed bundles hold a placeholder in place of a real library, so a load whose
%% signatures pass fails afterwards, loading the library (code 2). A failed signature check
%% stops the load earlier, as a bundle error (code 11).

load_bundle___slh_dsa_trusted_key___passes_signature_checks(Config) ->
    process_flag(trap_exit, true),

    Results = [
        rustbridge_plugin:start_link_bundle(
            test_bundle(Config, Name), #{}, #{trusted_public_key => ?SLH_DSA_KEY}
        )
     || Name <- ["signed.rbp", "signed-slh-dsa.rbp"]
    ],

    [{error, {2, _}}, {error, {2, _}}] = Results.

load_bundle___other_slh_dsa_key___returns_verification_error(Config) ->
    process_flag(trap_exit, true),

    {error, {11, Message}} = rustbridge_plugin:start_link_bundle(
        test_bundle(Config, "signed.rbp"), #{}, #{trusted_public_key => ?OTHER_SLH_DSA_KEY}
    ),

    true = binary:match(Message, <<"verification failed">>) =/= nomatch.

load_bundle___slh_dsa_only_bundle_with_ed25519_key___returns_error(Config) ->
    process_flag(trap_exit, true),

    {error, {11, Message}} = rustbridge_plugin:start_link_bundle(
        test_bundle(Config, "signed-slh-dsa.rbp"), #{}, #{trusted_public_key => ?ED25519_KEY}
    ),

    true = binary:match(Message, <<"manifest.json.minisig">>) =/= nomatch.

load_bundle___embedded_keys___passes_signature_checks(Config) ->
    process_flag(trap_exit, true),

    Results = [
        rustbridge_plugin:start_link_bundle(
            test_bundle(Config, Name), #{}, #{embedded_key_integrity_only => true}
        )
     || Name <- ["signed.rbp", "signed-slh-dsa.rbp"]
    ],

    [{error, {2, _}}, {error, {2, _}}] = Results.

%% Copy a shared test bundle into this test's own directory: loading one extracts its library
%% next to it, which would otherwise leave files in the repository's testdata.
test_bundle(Config, Name) ->
    Copy = filename:join(?config(priv_dir, Config), Name),
    {ok, _} = file:copy(filename:join(?config(testdata, Config), Name), Copy),
    Copy.

%% ---------------------------------------------------------------------------
%% Helpers
%% ---------------------------------------------------------------------------

%% Start a call that takes this long, and return while it runs.
start_slow_call(Plugin, DurationMs) ->
    Request = json:encode(#{<<"duration_ms">> => DurationMs}),
    spawn(fun() -> catch rustbridge_plugin:call(Plugin, <<"test.sleep">>, Request, infinity) end),
    timer:sleep(200).

%% The port is the first field of the server's state.
driver_os_pid(Plugin) ->
    Port = element(2, sys:get_state(Plugin)),
    {os_pid, OsPid} = erlang:port_info(Port, os_pid),
    OsPid.

os_process_exists(OsPid) ->
    os:cmd("kill -0 " ++ integer_to_list(OsPid) ++ " 2>/dev/null && echo yes") =:= "yes\n".

wait_for_exit(OsPid, RemainingMs) when RemainingMs =< 0 ->
    {still_running, OsPid};
wait_for_exit(OsPid, RemainingMs) ->
    case os_process_exists(OsPid) of
        false ->
            ok;
        true ->
            timer:sleep(100),
            wait_for_exit(OsPid, RemainingMs - 100)
    end.
