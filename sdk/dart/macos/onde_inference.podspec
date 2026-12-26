Pod::Spec.new do |s|
  s.name             = 'onde_inference'
  s.version          = '1.0.2'
  s.summary          = 'On-device LLM inference SDK for Flutter (macOS).'
  s.description      = 'Runs open-weight models such as Qwen locally on macOS with Metal acceleration.'
  s.homepage         = 'https://ondeinference.com'
  s.license          = { :type => 'MIT', :file => '../LICENSE' }
  s.author           = { 'Onde Inference' => 'hello@ondeinference.com' }
  s.source           = { :path => '.' }
  s.source_files     = 'Classes/**/*'
  s.dependency 'FlutterMacOS'
  s.platform = :osx, '12.0'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.swift_version = '5.0'
  s.resource_bundles = {
    'onde_inference_privacy' => ['onde_inference/Sources/onde_inference/PrivacyInfo.xcprivacy']
  }

  s.script_phases = [
    {
      :name => 'Build Rust bridge (onde_inference_dart)',
      :script => <<~SHELL,
        set -e
        # Xcode 27 beta exports deployment vars for the newest SDK version,
        # which can break Rust proc-macro loading during pod builds.
        # Keep SDKROOT so clang can find system headers, but clear deployment
        # and linker overrides so cargo uses stable defaults.
        unset MACOSX_DEPLOYMENT_TARGET IPHONEOS_DEPLOYMENT_TARGET \
              TVOS_DEPLOYMENT_TARGET LDFLAGS LD RUSTFLAGS
        RUST_DIR="${PODS_TARGET_SRCROOT}/../rust"
        cd "$RUST_DIR"
        # Workspace member: artifacts go to the workspace target/, not rust/target/.
        TARGET_DIR=$(cargo metadata --format-version 1 --no-deps \
          | sed -nE 's/.*"target_directory":"([^"]*)".*/\\1/p')
        ARCH=$(uname -m)
        if [[ "$ARCH" == "arm64" ]]; then
          TARGET="aarch64-apple-darwin"
        else
          TARGET="x86_64-apple-darwin"
        fi
        cargo build --release --target "$TARGET"
        cp "$TARGET_DIR/$TARGET/release/libonde_inference_dart.a" \
           "${PODS_TARGET_SRCROOT}/libonde_inference_dart.a"
      SHELL
      :execution_position => :before_compile,
      :output_files => ["${PODS_TARGET_SRCROOT}/libonde_inference_dart.a"],
    }
  ]

  s.frameworks = 'SystemConfiguration'

  s.pod_target_xcconfig = {
    'DEFINES_MODULE' => 'YES',
    'OTHER_LDFLAGS'  => '-force_load ${PODS_TARGET_SRCROOT}/libonde_inference_dart.a',
  }
  s.preserve_paths = '../rust/**/*'
end
