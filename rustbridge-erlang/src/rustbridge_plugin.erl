-module(rustbridge_plugin).
-behaviour(gen_server).

-include("rustbridge.hrl").

%% Same code the port driver uses for a protocol error.
-define(PROTOCOL_ERROR, 200).

%% Public API
-export([
    start_link/2,
    start_link/3,
    start_link/4,
    start_link_bundle/3,
    start_link_bundle/4,
    call/3,
    call/4,
    call_raw/3,
    call_raw/4,
    get_state/1,
    get_rejected_count/1,
    set_log_level/2,
    shutdown/1,
    stop/1
]).

%% gen_server callbacks
-export([init/1, handle_call/3, handle_cast/2, handle_info/2, terminate/2]).

-record(state, {
    port :: port() | undefined,
    pending = #{} :: #{pos_integer() => {pid(), reference()}},
    log_handler :: fun((#log_entry{}) -> ok) | undefined
}).

%% ---------------------------------------------------------------------------
%% Public API
%% ---------------------------------------------------------------------------

%% @doc Start a plugin from a shared library path.
-spec start_link(string() | binary(), #plugin_config{} | map()) ->
    {ok, pid()} | {error, term()}.
start_link(Path, Config) ->
    gen_server:start_link(?MODULE, {path, Path, Config, #{}}, []).

%% @doc Start a named plugin from a shared library path.
-spec start_link(atom(), string() | binary(), #plugin_config{} | map()) ->
    {ok, pid()} | {error, term()}.
start_link(Name, Path, Config) ->
    gen_server:start_link({local, Name}, ?MODULE, {path, Path, Config, #{}}, []).

%% @doc Start a named plugin with options (e.g., log_handler).
-spec start_link(atom(), string() | binary(), #plugin_config{} | map(), map()) ->
    {ok, pid()} | {error, term()}.
start_link(Name, Path, Config, Opts) ->
    gen_server:start_link({local, Name}, ?MODULE, {path, Path, Config, Opts}, []).

%% @doc Start a plugin from a .rbp bundle.
%%
%% Options:
%% - trusted_public_key: the minisign public key that the bundle's signatures must match.
%%   Required unless verify_signatures is false. Get it from the plugin's author, not from
%%   the bundle. An Ed25519 key ("RW...") checks the bundle's Ed25519 signatures and an
%%   SLH-DSA key ("U0...") its SLH-DSA signatures; the others are ignored.
%% - verify_signatures: set to false to load a bundle without verifying it (default: true).
%% - embedded_key_integrity_only: set to true to verify against the keys inside the bundle,
%%   of every algorithm it has a key for, when there is no trusted_public_key. This detects
%%   corruption, but not tampering.
%% - log_handler: a function that receives log entries.
-spec start_link_bundle(string() | binary(), #plugin_config{} | map(), map()) ->
    {ok, pid()} | {error, term()}.
start_link_bundle(BundlePath, Config, Opts) when not is_atom(BundlePath) ->
    gen_server:start_link(?MODULE, {bundle, BundlePath, Config, Opts}, []).

%% @doc Start a named plugin from a .rbp bundle. Takes the same options as start_link_bundle/3.
-spec start_link_bundle(atom(), string() | binary(), #plugin_config{} | map(), map()) ->
    {ok, pid()} | {error, term()}.
start_link_bundle(Name, BundlePath, Config, Opts) ->
    gen_server:start_link({local, Name}, ?MODULE, {bundle, BundlePath, Config, Opts}, []).

%% @doc Make a JSON transport call to the plugin (5 second timeout).
-spec call(plugin_ref(), type_tag(), iodata()) -> call_result().
call(PluginRef, TypeTag, Request) ->
    call(PluginRef, TypeTag, Request, 5000).

%% @doc Make a JSON transport call with explicit timeout.
-spec call(plugin_ref(), type_tag(), iodata(), timeout()) -> call_result().
call(PluginRef, TypeTag, Request, Timeout) ->
    request(PluginRef, Timeout, fun(Id) ->
        rustbridge_protocol:encode_call(Id, TypeTag, Request)
    end).

%% @doc Make a binary transport call (5 second timeout).
-spec call_raw(plugin_ref(), non_neg_integer(), iodata()) -> raw_result().
call_raw(PluginRef, MessageId, Data) ->
    call_raw(PluginRef, MessageId, Data, 5000).

%% @doc Make a binary transport call with explicit timeout.
-spec call_raw(plugin_ref(), non_neg_integer(), iodata(), timeout()) -> raw_result().
call_raw(PluginRef, MessageId, Data, Timeout) ->
    case
        request(PluginRef, Timeout, fun(Id) ->
            rustbridge_protocol:encode_call_raw(Id, MessageId, Data)
        end)
    of
        {ok, ResponseB64} when is_binary(ResponseB64) ->
            {ok, base64:decode(ResponseB64)};
        {error, _} = Err ->
            Err
    end.

%% @doc Get the plugin lifecycle state.
-spec get_state(plugin_ref()) -> {ok, lifecycle_state()} | {error, term()}.
get_state(PluginRef) ->
    case request(PluginRef, 5000, fun rustbridge_protocol:encode_get_state/1) of
        {ok, StateBin} when is_binary(StateBin) ->
            {ok, binary_to_atom(StateBin, utf8)};
        {error, _} = Err ->
            Err
    end.

%% @doc Get the number of requests rejected due to concurrency limits.
-spec get_rejected_count(plugin_ref()) -> {ok, non_neg_integer()} | {error, term()}.
get_rejected_count(PluginRef) ->
    request(PluginRef, 5000, fun rustbridge_protocol:encode_get_rejected_count/1).

%% @doc Set the plugin log level.
-spec set_log_level(plugin_ref(), rustbridge_log:level()) -> ok | {error, term()}.
set_log_level(PluginRef, Level) ->
    EncodeFun = fun(Id) ->
        rustbridge_protocol:encode_set_log_level(Id, rustbridge_log:to_code(Level))
    end,
    case request(PluginRef, 5000, EncodeFun) of
        {ok, _} -> ok;
        {error, _} = Err -> Err
    end.

%% @doc Shutdown the plugin gracefully.
-spec shutdown(plugin_ref()) -> ok | {error, term()}.
shutdown(PluginRef) ->
    case request(PluginRef, 5000, fun rustbridge_protocol:encode_shutdown/1) of
        {ok, _} -> ok;
        {error, _} = Err -> Err
    end.

%% @doc Stop the gen_server (sends shutdown first).
-spec stop(plugin_ref()) -> ok.
stop(PluginRef) ->
    gen_server:stop(PluginRef).

%% ---------------------------------------------------------------------------
%% gen_server callbacks
%% ---------------------------------------------------------------------------

init({path, Path, Config, Opts}) ->
    LogHandler = maps:get(log_handler, Opts, undefined),
    ConfigMap = to_config_map(Config),
    Port = open_driver_port(),
    State = #state{port = Port, log_handler = LogHandler},
    case
        send_and_wait(State, fun(Id) -> rustbridge_protocol:encode_load(Id, Path, ConfigMap) end)
    of
        {ok, _Data, State1} ->
            {ok, State1};
        {error, Reason, _State1} ->
            port_close(Port),
            {stop, Reason}
    end;
init({bundle, BundlePath, Config, Opts}) ->
    LogHandler = maps:get(log_handler, Opts, undefined),
    ConfigMap = to_config_map(Config),
    BundleOpts = maps:with(
        [verify_signatures, trusted_public_key, embedded_key_integrity_only], Opts
    ),
    Port = open_driver_port(),
    State = #state{port = Port, log_handler = LogHandler},
    case
        send_and_wait(State, fun(Id) ->
            rustbridge_protocol:encode_load_bundle(Id, BundlePath, ConfigMap, BundleOpts)
        end)
    of
        {ok, _Data, State1} ->
            {ok, State1};
        {error, Reason, _State1} ->
            port_close(Port),
            {stop, Reason}
    end.

handle_call({request, Id, Frame}, From, State) ->
    send_to_port(State#state.port, Frame),
    {noreply, add_pending(State, Id, From)};
handle_call(_Request, _From, State) ->
    {reply, {error, unknown_request}, State}.

handle_cast(_Msg, State) ->
    {noreply, State}.

handle_info({Port, {data, Data}}, #state{port = Port} = State) ->
    case rustbridge_protocol:decode_message(Data) of
        {response, Id, Result} ->
            State1 = reply_pending(State, Id, Result),
            {noreply, State1};
        {log, LogEntry} ->
            handle_log(State, LogEntry),
            {noreply, State};
        {error, Reason} ->
            logger:warning("rustbridge: failed to decode port message: ~p", [Reason]),
            {noreply, State}
    end;
handle_info({Port, {exit_status, _Code}}, #state{port = Port} = State) ->
    %% Port driver crashed - fail all pending callers
    State1 = fail_all_pending(State, {error, port_crashed}),
    {stop, port_crashed, State1#state{port = undefined}};
handle_info(_Info, State) ->
    {noreply, State}.

terminate(_Reason, #state{port = undefined}) ->
    ok;
terminate(_Reason, #state{port = Port}) ->
    %% Best-effort: send shutdown command before closing port
    try
        ShutdownCmd = rustbridge_protocol:encode_shutdown(new_request_id()),
        port_command(Port, ShutdownCmd)
    catch
        _:_ -> ok
    end,
    try
        port_close(Port),
        ok
    catch
        _:_ -> ok
    end.

%% ---------------------------------------------------------------------------
%% Internal helpers
%% ---------------------------------------------------------------------------

open_driver_port() ->
    DriverPath = driver_path(),
    open_port(
        {spawn_executable, DriverPath},
        [{packet, 4}, binary, exit_status, use_stdio]
    ).

driver_path() ->
    PrivDir = code:priv_dir(rustbridge),
    filename:join(PrivDir, "rustbridge-port-driver").

%% Request ids are unique within the VM, so a caller can put its id in the frame it
%% encodes and the server never needs to allocate one.
new_request_id() ->
    erlang:unique_integer([positive]).

%% Encode a frame in the calling process, then hand it to the server. A request that cannot
%% be encoded (for example a payload that is not valid UTF-8) is returned as an error
%% instead of reaching the server.
request(PluginRef, Timeout, EncodeFun) ->
    Id = new_request_id(),
    case encode_request(EncodeFun, Id) of
        {ok, Frame} ->
            gen_server:call(PluginRef, {request, Id, Frame}, Timeout);
        {error, _} = Err ->
            Err
    end.

encode_request(EncodeFun, Id) ->
    try
        Frame = EncodeFun(Id),
        case rustbridge_protocol:check_frame_size(Frame) of
            ok -> {ok, Frame};
            {error, TooLarge} -> {error, {?PROTOCOL_ERROR, TooLarge}}
        end
    catch
        error:Reason ->
            Message = io_lib:format("invalid request: ~p", [Reason]),
            {error, {?PROTOCOL_ERROR, unicode:characters_to_binary(Message)}}
    end.

add_pending(#state{pending = Pending} = State, Id, From) ->
    State#state{pending = Pending#{Id => From}}.

reply_pending(#state{pending = Pending} = State, Id, Result) ->
    case maps:take(Id, Pending) of
        {From, Pending1} ->
            gen_server:reply(From, Result),
            State#state{pending = Pending1};
        error ->
            %% Unexpected response id, ignore
            State
    end.

fail_all_pending(#state{pending = Pending} = State, Error) ->
    maps:foreach(fun(_Id, From) -> gen_server:reply(From, Error) end, Pending),
    State#state{pending = #{}}.

send_to_port(Port, Data) ->
    port_command(Port, Data).

%% Synchronous send-and-wait used only during init.
send_and_wait(State, EncodeFun) ->
    Id = new_request_id(),
    Frame = EncodeFun(Id),
    send_to_port(State#state.port, Frame),
    receive
        {Port, {data, RespData}} when Port =:= State#state.port ->
            case rustbridge_protocol:decode_message(RespData) of
                {response, Id, {ok, Data}} ->
                    {ok, Data, State};
                {response, Id, {error, Reason}} ->
                    {error, Reason, State};
                {log, LogEntry} ->
                    handle_log(State, LogEntry),
                    %% Keep waiting for the actual response
                    wait_for_response(State, Id)
            end;
        {Port, {exit_status, Code}} when Port =:= State#state.port ->
            {error, {port_exit, Code}, State}
    after 30000 ->
        {error, init_timeout, State}
    end.

wait_for_response(State, Id) ->
    receive
        {Port, {data, RespData}} when Port =:= State#state.port ->
            case rustbridge_protocol:decode_message(RespData) of
                {response, Id, {ok, Data}} ->
                    {ok, Data, State};
                {response, Id, {error, Reason}} ->
                    {error, Reason, State};
                {log, LogEntry} ->
                    handle_log(State, LogEntry),
                    wait_for_response(State, Id)
            end;
        {Port, {exit_status, Code}} when Port =:= State#state.port ->
            {error, {port_exit, Code}, State}
    after 30000 ->
        {error, init_timeout, State}
    end.

handle_log(#state{log_handler = undefined}, #log_entry{
    level = Level, target = Target, message = Message
}) ->
    %% Default: route to OTP logger
    LoggerLevel = rustbridge_log:to_logger_level(Level),
    logger:log(LoggerLevel, Message, #{domain => [rustbridge], target => Target});
handle_log(#state{log_handler = Handler}, LogEntry) ->
    %% Custom handler
    try
        Handler(LogEntry)
    catch
        _:_ -> ok
    end.

to_config_map(Config) when is_map(Config) ->
    Config;
to_config_map(Config) when is_tuple(Config), element(1, Config) =:= plugin_config ->
    rustbridge_config:to_json_map(Config).
