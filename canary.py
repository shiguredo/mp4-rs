import argparse
import json
import re
import subprocess
from typing import Optional


# ファイルを読み込み、バージョンを更新
def update_version(file_path: str, dry_run: bool) -> Optional[str]:
    with open(file_path, "r", encoding="utf-8") as f:
        content: str = f.read()

    # [package] セクション内のバージョンのみを取得
    package_section_match = re.search(
        r'\[package\].*?version\s*=\s*"([\d\.\w-]+)"',
        content,
        re.DOTALL
    )
    if not package_section_match:
        raise ValueError("Version not found in [package] section of Cargo.toml")

    current_version: str = package_section_match.group(1)

    # [package] セクションの開始位置を見つける
    package_start = content.find('[package]')
    # 次のセクション ([dependencies] など) の開始位置を見つける
    next_section = re.search(r'\n\[(?!package)', content[package_start:])
    if next_section:
        package_end = package_start + next_section.start()
        package_content = content[package_start:package_end]
    else:
        package_content = content[package_start:]

    # [package] セクション内のバージョンを更新
    if "-canary." in current_version:
        updated_package, count = re.subn(
            r'(version\s*=\s*")(\d+\.\d+\.\d+-canary\.)(\d+)',
            lambda m: f"{m.group(1)}{m.group(2)}{int(m.group(3)) + 1}",
            package_content,
            count=1  # 最初の1つだけを更新
        )
    else:
        # -canary.X がない場合、次のマイナーバージョンにして -canary.0 を追加
        updated_package, count = re.subn(
            r'(version\s*=\s*")(\d+)\.(\d+)\.(\d+)',
            lambda m: f"{m.group(1)}{m.group(2)}.{int(m.group(3)) + 1}.0-canary.0",
            package_content,
            count=1  # 最初の1つだけを更新
        )

    if count == 0:
        raise ValueError("Version not found or incorrect format in [package] section")

    # 元のコンテンツの [package] セクション部分を更新後の内容に置き換える
    if next_section:
        new_content = content[:package_start] + updated_package + content[package_end:]
    else:
        new_content = content[:package_start] + updated_package

    # 新しいバージョンを確認 ([package] セクションから)
    new_package_version_match = re.search(
        r'\[package\].*?version\s*=\s*"([\d\.\w-]+)"',
        new_content,
        re.DOTALL
    )
    if not new_package_version_match:
        raise ValueError("Failed to extract the new version after the update.")

    new_version: str = new_package_version_match.group(1)

    print(f"Current version: {current_version}")
    print(f"New version: {new_version}")
    confirmation: str = (
        input("Do you want to update the version? (Y/n): ").strip().lower()
    )

    if confirmation != "y":
        print("Version update canceled.")
        return None

    # Dry-run 時の動作
    if dry_run:
        print("Dry-run: Version would be updated to:")
        print(new_content)
    else:
        with open(file_path, "w", encoding="utf-8") as f:
            f.write(new_content)
        print(f"Version updated in Cargo.toml to {new_version}")

    return new_version


# crates/wasm/js/package.json の version を Cargo.toml と同じ値に更新する
# sync-version.mjs と同じく 2 スペースインデントと末尾の改行で書き出す
def update_package_json_version(
    file_path: str, new_version: str, dry_run: bool
) -> None:
    with open(file_path, "r", encoding="utf-8") as f:
        package_json: dict[str, object] = json.load(f)

    if "version" not in package_json:
        raise ValueError(f"Version not found in {file_path}")

    package_json["version"] = new_version

    if dry_run:
        print(f"Dry-run: Would update version in {file_path} to {new_version}")
        return

    with open(file_path, "w", encoding="utf-8") as f:
        f.write(json.dumps(package_json, ensure_ascii=False, indent=2) + "\n")

    print(f"Version updated in {file_path} to {new_version}")


# cargo update shiguredo_mp4 を実行
# fuzz はルートの workspace から exclude されて独自の Cargo.lock を持つため、fuzz でも実行する
def run_cargo_update(dry_run: bool) -> None:
    if dry_run:
        print("Dry-run: Would run 'cargo update shiguredo_mp4'")
        print("Dry-run: Would run 'cargo update shiguredo_mp4' in fuzz")
    else:
        subprocess.run(["cargo", "update", "shiguredo_mp4"], check=True)
        print("cargo update shiguredo_mp4 executed")
        subprocess.run(["cargo", "update", "shiguredo_mp4"], check=True, cwd="fuzz")
        print("cargo update shiguredo_mp4 executed in fuzz")


# git コミット、タグ、プッシュを実行
def git_commit_version(new_version: str, dry_run: bool) -> None:
    commit_paths: list[str] = [
        "Cargo.toml",
        "Cargo.lock",
        "fuzz/Cargo.lock",
        "crates/wasm/js/package.json",
    ]

    if dry_run:
        joined_paths: str = " ".join(commit_paths)
        print(f"Dry-run: Would run 'git add {joined_paths}'")
        print(f"Dry-run: Would run '[canary] Bump version to {new_version}'")
    else:
        subprocess.run(["git", "add", *commit_paths], check=True)
        subprocess.run(
            ["git", "commit", "-m", f"[canary] Bump version to {new_version}"],
            check=True,
        )
        print(f"Version bumped and committed: {new_version}")


# git コミット、タグ、プッシュを実行
def git_operations_after_build(new_version: str, dry_run: bool) -> None:
    if dry_run:
        print(f"Dry-run: Would run 'git tag {new_version}'")
        print("Dry-run: Would run 'git push'")
        print(f"Dry-run: Would run 'git push origin {new_version}'")
    else:
        subprocess.run(["git", "tag", new_version], check=True)
        subprocess.run(["git", "push"], check=True)
        subprocess.run(["git", "push", "origin", new_version], check=True)


# メイン処理
def main() -> None:
    parser = argparse.ArgumentParser(
        description="Update Cargo.toml version and commit changes."
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Run in dry-run mode without making actual changes",
    )
    args = parser.parse_args()

    cargo_toml_path: str = "Cargo.toml"
    package_json_path: str = "crates/wasm/js/package.json"

    # バージョン更新
    new_version: Optional[str] = update_version(cargo_toml_path, args.dry_run)

    if not new_version:
        return  # ユーザーが確認をキャンセルした場合、処理を中断

    # npm パッケージのバージョンも Cargo.toml に合わせる
    update_package_json_version(package_json_path, new_version, args.dry_run)

    # cargo update shiguredo_mp4 を実行
    run_cargo_update(args.dry_run)

    # バージョン更新後に git commit
    git_commit_version(new_version, args.dry_run)

    # git タグ付け、プッシュ
    git_operations_after_build(new_version, args.dry_run)


if __name__ == "__main__":
    main()
