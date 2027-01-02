{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.voxloom;
  audio = cfg.ebook2audiobook;
  fish = cfg.fishAudio;
  source = pkgs.applyPatches {
    name = "ebook2audiobook-narration-source";
    src = audio.source;
    patches = [ ./narration.patch ./inference-timeout.patch ./require-cuda.patch ./native-cuda.patch ./shared-fish-router.patch ./expressive-narration.patch ];
    postPatch = ''
      cp ${../../../tools/narration-direction.py} lib/classes/tts_engines/workers/voxloom_narration.py
      cp ${../../../tools/voxloom-pipeline-trace.py} lib/classes/tts_engines/workers/voxloom_pipeline_trace.py
    '';
  };
  ebook = lib.getExe (
    pkgs.callPackage (audio.source + "/nix/package.nix") {
      fetchFromGitHub = _: source;
      buildFHSEnv = args: pkgs.buildFHSEnv (args // {
        profile = (args.profile or "") + lib.optionalString (fish.enable && fish.gpuOnly) ''
          ${lib.optionalString (lib.hasPrefix "/" audio.nvidiaSmi) ''export PATH=${lib.escapeShellArg (builtins.dirOf audio.nvidiaSmi)}:$PATH''}
          export LD_LIBRARY_PATH=/run/opengl-driver/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
        '';
      });
    }
  );
  gpuOrder = pkgs.writeShellScript "voxloom-audiobook-gpus" ''
    ${pkgs.coreutils}/bin/timeout 10 ${audio.nvidiaSmi} --query-gpu=uuid,memory.free,memory.total --format=csv,noheader,nounits |
      ${pkgs.gawk}/bin/awk -F, -v min="$1" -v total="''${2:-0}" '$2 >= min && $3 >= total' |
      ${pkgs.coreutils}/bin/sort -t, -k2nr | ${pkgs.coreutils}/bin/cut -d, -f1
  '';
  engineArgs =
    if fish.enable then
      "--tts_engine fish_audio --voice ${lib.escapeShellArg "${fish.directory}/fish/voices/studio_narrator.wav"}"
    else
      "--tts_engine kokoro_tts";
  command = pkgs.writeShellScript "voxloom-audiobook" ''
    set -eu
    export E2A_HOME=${lib.escapeShellArg audio.directory}
    export DO_NOT_TRACK=1
    output="$2"
    manifest_book="$(${pkgs.coreutils}/bin/dirname "$output")/text/narration.epub"
    if [ -s "$manifest_book" ]; then
      set -- "$manifest_book" "$2" "$3"
    fi
    device_file="$(${pkgs.coreutils}/bin/dirname "$output")/generation-device"
    printf '%s\n' 'Waiting for converter' > "$device_file"
    # The workflow ID is stable for the job, including across device changes and
    # daemon restarts. E2A resumes completed sentences from its own session.
    session=$(${pkgs.coreutils}/bin/basename "$(${pkgs.coreutils}/bin/dirname "$output")")
    ${lib.optionalString (fish.enable && fish.gpuOnly) ''
      session=$(${pkgs.python3}/bin/python3 -c 'import sys, uuid; print(uuid.uuid5(uuid.NAMESPACE_URL, "voxloom-production-v3/" + sys.argv[1]))' "$session")
    ''}
    mkdir -p "$(${pkgs.coreutils}/bin/dirname "$E2A_HOME")"
    exec 9>"$E2A_HOME.lock"
    ${pkgs.util-linux}/bin/flock 9
    # Adopt a legacy interrupted session only if its source copy is byte-identical
    # and newer than this job's input. Newly submitted regenerations get fresh IDs.
    marker="$(${pkgs.coreutils}/bin/dirname "$output")/.ebook2audiobook-session-v3"
    if [ -s "$marker" ]; then
      read -r session < "$marker"
    elif [ ! -d "$E2A_HOME/tmp/proc-$session" ] && ${if fish.enable && fish.gpuOnly then "false" else "true"}; then
      latest=""
      for previous in "$E2A_HOME"/tmp/proc-*/*/"$(${pkgs.coreutils}/bin/basename "$1")"; do
        [ -f "$previous" ] && [ "$previous" -nt "$1" ] || continue
        [ -z "$latest" ] || [ "$previous" -nt "$latest" ] || continue
        if ${pkgs.diffutils}/bin/cmp -s "$previous" "$1"; then latest="$previous"; fi
      done
      if [ -n "$latest" ]; then
        legacy=$(${pkgs.coreutils}/bin/basename "$(${pkgs.coreutils}/bin/dirname "$(${pkgs.coreutils}/bin/dirname "$latest")")")
        session="''${legacy#proc-}"
      fi
      printf '%s\n' "$session" > "$marker"
    fi
    ${lib.optionalString (fish.enable && fish.gpuOnly) ''
      # A source-coverage failure cannot be repaired by reusing the old
      # converter session. Keep its diagnostics and audio, and start a fresh
      # deterministic session once with the corrected extraction pipeline.
      job_dir="$(${pkgs.coreutils}/bin/dirname "$output")"
      report="$job_dir/audiobook-quality.json"
      recovery_audio="$job_dir/.source-recovery-v1-output"
      if [ -s "$report" ] && ${pkgs.jq}/bin/jq -e 'any(.[]; .source_passed == false)' "$report" >/dev/null; then
        session=$(${pkgs.python3}/bin/python3 -c 'import sys, uuid; print(uuid.uuid5(uuid.NAMESPACE_URL, "voxloom-source-recovery-v1/" + sys.argv[1]))' "$(${pkgs.coreutils}/bin/basename "$job_dir")")
        if [ ! -e "$recovery_audio" ] && [ -d "$output" ]; then
          mv "$output" "$recovery_audio"
        fi
        mkdir -p "$output"
        printf '%s\n' "$session" > "$marker.partial"
        mv "$marker.partial" "$marker"
      fi
    ''}
    convert() {
      printf 'r\n' | ${ebook} --headless --workflow "$session" --ebook "$1" --language "$3" ${engineArgs} --device "$4" --output_dir "$2" --output_format m4b
    }
    has_audio() {
      [ -n "$(${pkgs.findutils}/bin/find "$1" -type f -name '*.m4b' -print -quit)" ]
    }
    ${lib.optionalString fish.enable ''
      # Reuse the pinned GGUF when the upstream bootstrap has installed its app.
      if [ -f "$E2A_HOME/VERSION.txt" ]; then
        cache="$E2A_HOME/models/tts/audiocpp/audio-cpp--audio.cpp-gguf/Fish-Audio-S2-Pro-GGUF"
        mkdir -p "$cache"
        if [ ! -e "$cache/fish-audio-s2-pro-q8_0.gguf" ]; then
          ln ${lib.escapeShellArg "${fish.directory}/fish/fish-audio-s2-pro-q8_0.gguf"} "$cache/fish-audio-s2-pro-q8_0.gguf" || cp ${lib.escapeShellArg "${fish.directory}/fish/fish-audio-s2-pro-q8_0.gguf"} "$cache/fish-audio-s2-pro-q8_0.gguf"
        fi
      fi
      ${lib.optionalString (!fish.gpuOnly) ''
      if [ -n "$(${gpuOrder} 0 8192)" ]; then
        for i in $(${pkgs.coreutils}/bin/seq 1 ${toString (audio.gpuWaitSeconds / 5)}); do
          [ -n "$(${gpuOrder} 8192)" ] && break
          sleep 5
        done
      fi
      ''}
    ''}
    ${if fish.enable && fish.gpuOnly then ''
    # Fish audio uses the same queued GPU router as native podcasts. The router
    # takes the per-request GPU lock and handles small retries without losing E2A's completed sentences.
    device=$(${audio.nvidiaSmi} -i ${lib.escapeShellArg fish.gpuUuid} --query-gpu=name --format=csv,noheader) || device="CUDA"
    printf '%s\n' "$device (Fish Audio router)" > "$device_file"
    export VOXLOOM_REQUIRE_CUDA=1
    export VOXLOOM_GPU_UUID=${lib.escapeShellArg fish.gpuUuid}
    export VOXLOOM_FISH_ROUTER=http://127.0.0.1:${toString fish.port}/v1/audio/speech
    ${lib.optionalString (cfg.credentials ? openrouter-key) ''
      if [ "''${VOXLOOM_FISH_MODEL:-}" = fish-audio/s2-pro ]; then
        export VOXLOOM_FISH_ROUTER=http://127.0.0.1:${toString fish.turboPort}/v1/audio/speech
        printf '%s\n' 'OpenRouter Fish S2 Pro' > "$device_file"
      fi
    ''}
    export VOXLOOM_TRACE_JOB=$(${pkgs.coreutils}/bin/basename "$(${pkgs.coreutils}/bin/dirname "$output")")
    export VOXLOOM_TRACE_DIR="$(${pkgs.coreutils}/bin/dirname "$(${pkgs.coreutils}/bin/dirname "$output")")/.pipeline-traces"
    export VOXLOOM_NARRATION_PLAN="$(${pkgs.coreutils}/bin/dirname "$output")/narration-plan.json"
    export VOXLOOM_NARRATION_REPAIR="$(${pkgs.coreutils}/bin/dirname "$output")/narration-repair.json"
    CUDA_VISIBLE_DEVICES=${lib.escapeShellArg fish.gpuUuid} convert "$1" "$2" "$3" CUDA
    if ! has_audio "$2"; then
      echo "ebook2audiobook did not produce an M4B; completed sentences will be resumed" >&2
      exit 1
    fi
    ${lib.optionalString cfg.nativeNotebook.enable ''
      if [ -s "$(${pkgs.coreutils}/bin/dirname "$output")/text/manifest.json" ]; then
        PYTHONPATH=${../../../tools} ${pkgs.python3}/bin/python3 ${../../../tools/audiobook-production.py} \
          --ffmpeg ${pkgs.ffmpeg}/bin/ffmpeg --ffprobe ${pkgs.ffmpeg}/bin/ffprobe \
          --output "$output" --manifest "$(${pkgs.coreutils}/bin/dirname "$output")/text/manifest.json" \
          ${lib.optionalString fish.qualityCheck "--verify-url http://127.0.0.1:${toString fish.port}/v1/audio/verify"} \
          ${lib.optionalString (cfg.nativeNotebook.originalCue != null) "--cue ${lib.escapeShellArg cfg.nativeNotebook.originalCue}"}
      fi
    ''}
    '' else ''
    try_gpus() {
      for gpu in $(${gpuOrder} ${if fish.enable then "8192" else "0"}); do
        attempt=$(${pkgs.coreutils}/bin/mktemp -d "$output/gpu.XXXXXX")
        device=$(${audio.nvidiaSmi} -i "$gpu" --query-gpu=name --format=csv,noheader | head -n 1) || device="CUDA"
        printf '%s\n' "$device" > "$device_file"
        if CUDA_VISIBLE_DEVICES="$gpu" convert "$1" "$attempt" "$3" CUDA && has_audio "$attempt"; then
          return 0
        fi
        ${pkgs.coreutils}/bin/rm -rf -- "$attempt"
      done
      return 1
    }
    if try_gpus "$1" "$2" "$3"; then exit 0; fi
    # The CPU still provides overflow when the GPU cannot fit the model.
    printf '%s\n' 'CPU' > "$device_file"
    CUDA_VISIBLE_DEVICES="" convert "$1" "$output" "$3" CPU && has_audio "$output"
    ''}
  '';
in
{
  options.services.voxloom.ebook2audiobook = {
    enable = lib.mkEnableOption "ebook2audiobook generation with GPU and CPU fallback";
    source = lib.mkOption {
      type = lib.types.path;
      description = "Pinned ebook2audiobook source tree.";
    };
    directory = lib.mkOption {
      type = lib.types.str;
      default = "${cfg.models.directory}/ebook2audiobook";
    };
    nvidiaSmi = lib.mkOption {
      type = lib.types.str;
      default = "nvidia-smi";
    };
    gpuWaitSeconds = lib.mkOption {
      type = lib.types.ints.positive;
      default = 300;
      description = "Maximum wait for a capable GPU to free memory before starting Fish Audio on CPU.";
    };
  };
  config = lib.mkIf (cfg.enable && audio.enable) {
    services.voxloom.settings.generators.audiobook = {
      command = {
        program = toString command;
        args = [
          "{input}"
          "{output_dir}"
          "{language3}"
        ];
        timeout_secs = 604800;
      };
      ffprobe = "${pkgs.ffmpeg}/bin/ffprobe";
    };
    systemd.services.voxloom.serviceConfig = {
      RestrictNamespaces = lib.mkForce false;
      PrivateUsers = lib.mkForce false;
      ProcSubset = lib.mkForce "all";
      SystemCallFilter = lib.mkForce [ ];
    };
  };
}
