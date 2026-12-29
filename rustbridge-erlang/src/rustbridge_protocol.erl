-module(rustbridge_protocol).

-include("rustbridge.hrl").

-export([
    encode_load/3,
    encode_load_bundle/4,
    encode_call/3,
    encode_call_raw/3,
    encode_get_state/1,
    encode_get_rejected_count/1,
    encode_set_log_level/2,
    encode_shutdown/1,
    check_frame_size/1,
    decode_message/1
]).

%% ---------------------------------------------------------------------------
%% Encoding commands (Erlang -> port driver)
%% ---------------------------------------------------------------------------

-spec encode_load(non_neg_integer(), string() | binary(), map()) -> binary().
encode_load(Id, Path, ConfigMap) ->
    Cmd = #{
        <<"type">> => <<"load">>,
        <<"id">> => Id,
        <<"path">> => path_to_binary(Path),
        <<"config">> => ConfigMap
    },
    iolist_to_binary(json:encode(Cmd)).

-spec encode_load_bundle(non_neg_integer(), string() | binary(), map(), map()) -> binary().
encode_load_bundle(Id, Path, ConfigMap, Opts) ->
    Cmd0 = #{
        <<"type">> => <<"load_bundle">>,
        <<"id">> => Id,
        <<"path">> => path_to_binary(Path),
        <<"config">> => ConfigMap
    },
    Cmd1 =
        case maps:get(verify_signatures, Opts, undefined) of
            undefined -> Cmd0;
            V -> Cmd0#{<<"verify_signatures">> => V}
        end,
    Cmd2 =
        case maps:get(trusted_public_key, Opts, undefined) of
            undefined -> Cmd1;
            K -> Cmd1#{<<"trusted_public_key">> => to_binary(K)}
        end,
    Cmd3 =
        case maps:get(embedded_key_integrity_only, Opts, undefined) of
            undefined -> Cmd2;
            I -> Cmd2#{<<"embedded_key_integrity_only">> => I}
        end,
    iolist_to_binary(json:encode(Cmd3)).

-spec encode_call(non_neg_integer(), type_tag(), iodata()) -> binary().
encode_call(Id, TypeTag, Payload) ->
    Cmd = #{
        <<"type">> => <<"call">>,
        <<"id">> => Id,
        <<"type_tag">> => to_binary(TypeTag),
        <<"payload">> => iolist_to_binary(Payload)
    },
    iolist_to_binary(json:encode(Cmd)).

-spec encode_call_raw(non_neg_integer(), non_neg_integer(), iodata()) -> binary().
encode_call_raw(Id, MessageId, Data) ->
    Cmd = #{
        <<"type">> => <<"call_raw">>,
        <<"id">> => Id,
        <<"message_id">> => MessageId,
        <<"data">> => base64:encode(iolist_to_binary(Data))
    },
    iolist_to_binary(json:encode(Cmd)).

%% The port sends the frame's length in 32 bits. It would send a wrong length for a longer
%% frame, and the port driver would read the rest of the frame as other commands.
-spec check_frame_size(iodata()) -> ok | {error, binary()}.
check_frame_size(Frame) ->
    case iolist_size(Frame) of
        Size when Size =< 16#FFFFFFFF ->
            ok;
        Size ->
            Message = io_lib:format("request of ~b bytes is too large", [Size]),
            {error, iolist_to_binary(Message)}
    end.

-spec encode_get_state(non_neg_integer()) -> binary().
encode_get_state(Id) ->
    Cmd = #{
        <<"type">> => <<"get_state">>,
        <<"id">> => Id
    },
    iolist_to_binary(json:encode(Cmd)).

-spec encode_get_rejected_count(non_neg_integer()) -> binary().
encode_get_rejected_count(Id) ->
    Cmd = #{
        <<"type">> => <<"get_rejected_count">>,
        <<"id">> => Id
    },
    iolist_to_binary(json:encode(Cmd)).

-spec encode_set_log_level(non_neg_integer(), non_neg_integer()) -> binary().
encode_set_log_level(Id, LevelCode) ->
    Cmd = #{
        <<"type">> => <<"set_log_level">>,
        <<"id">> => Id,
        <<"level">> => LevelCode
    },
    iolist_to_binary(json:encode(Cmd)).

-spec encode_shutdown(non_neg_integer()) -> binary().
encode_shutdown(Id) ->
    Cmd = #{
        <<"type">> => <<"shutdown">>,
        <<"id">> => Id
    },
    iolist_to_binary(json:encode(Cmd)).

%% ---------------------------------------------------------------------------
%% Decoding messages (port driver -> Erlang)
%% ---------------------------------------------------------------------------

-spec decode_message(binary()) ->
    {response, non_neg_integer(), {ok, term()} | {error, {integer(), binary()}}}
    | {log, #log_entry{}}
    | {error, term()}.
decode_message(JsonBin) ->
    try
        Map = json:decode(JsonBin),
        case maps:get(<<"type">>, Map) of
            <<"response">> -> decode_response(Map);
            <<"log">> -> decode_log(Map);
            Other -> {error, {unknown_message_type, Other}}
        end
    catch
        _:_ -> {error, {decode_failed, JsonBin}}
    end.

%% ---------------------------------------------------------------------------
%% Internal
%% ---------------------------------------------------------------------------

decode_response(Map) ->
    Id = maps:get(<<"id">>, Map),
    case maps:get(<<"status">>, Map) of
        <<"ok">> ->
            Data = maps:get(<<"data">>, Map, null),
            {response, Id, {ok, Data}};
        <<"error">> ->
            Code = maps:get(<<"error_code">>, Map, 11),
            Msg = maps:get(<<"error_message">>, Map, <<"">>),
            {response, Id, {error, {Code, Msg}}}
    end.

decode_log(Map) ->
    Level = rustbridge_log:from_code(maps:get(<<"level">>, Map)),
    Target = maps:get(<<"target">>, Map, <<"">>),
    Message = maps:get(<<"message">>, Map, <<"">>),
    {log, #log_entry{level = Level, target = Target, message = Message}}.

to_binary(V) when is_binary(V) -> V;
to_binary(V) when is_list(V) -> list_to_utf8(V, unicode);
to_binary(V) when is_atom(V) -> atom_to_binary(V, utf8).

%% Encode a file name as the file module does. Without a Unicode locale, each character of a
%% string is a byte of the name.
path_to_binary(V) when is_list(V) -> list_to_utf8(V, file:native_name_encoding());
path_to_binary(V) -> to_binary(V).

list_to_utf8(List, OutEncoding) ->
    case unicode:characters_to_binary(List, unicode, OutEncoding) of
        Bin when is_binary(Bin) -> Bin;
        _ -> error(badarg)
    end.
