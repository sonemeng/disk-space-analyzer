#!/usr/bin/env python3
r"""
一次性工具：清理 Windows 回收站中的孤儿 $I 索引记录。

背景
----
Windows 回收站每删除一个顶层项，会在 <盘>:\$Recycle.Bin\<SID>\ 下生成一对文件：
    $R<ID>  实际数据（文件或目录）
    $I<ID>  索引元数据（原路径、删除时间、大小）

当回收站条目过多，系统"清空回收站"可能中途失败：$R 数据被删掉（空间已释放），
但 $I 索引残留成"孤儿"。资源管理器打开回收站时要逐条解析 $I 并核对 $R，
孤儿记录会让它反复失败重试，表现为打开卡死、清空极慢。

本脚本只做两件事：
    1. 统计孤儿 $I（有 $I、无对应 $R）
    2. 在显式加 --execute 时删除这些孤儿 $I

安全约束
--------
* 默认 **dry-run**，不加 --execute 绝不改动任何文件
* 只删"孤儿 $I"，绝不删除任何 $R 数据文件
* 配对完整的 $I/$R 一律不动
* 无权访问的 SID 目录（如 S-1-5-18）自动跳过
* 每一条被删记录都会打印原路径，便于追溯

用法
----
    python fix_recycle_bin_orphans.py              # 预览（只读，推荐先跑这个）
    python fix_recycle_bin_orphans.py --execute    # 实际删除孤儿 $I

建议以管理员身份运行，以便覆盖其他用户的 SID 目录。
"""

from __future__ import annotations

import argparse
import os
import struct
import string
import sys

# $I 记录头：8 字节版本 + 8 字节大小 + 8 字节 FILETIME + 4 字节路径字符数 + UTF-16 路径
I_HEADER_PATH_OFFSET = 28


def read_original_path(path: str) -> str:
    """从 $I 记录中解析出原始路径；失败返回空串。"""
    try:
        with open(path, "rb") as fh:
            data = fh.read(1400)
    except OSError:
        return ""
    if len(data) < I_HEADER_PATH_OFFSET:
        return ""
    try:
        name_len = struct.unpack("<I", data[24:28])[0]
        if name_len <= 0 or name_len > 600:
            return ""
        raw = data[I_HEADER_PATH_OFFSET:I_HEADER_PATH_OFFSET + name_len * 2]
        return raw.decode("utf-16-le").rstrip("\x00")
    except (struct.error, UnicodeDecodeError):
        return ""


def enumerate_recycle_bin():
    """遍历所有本地盘的回收站，产出 (sid_dir, i_name, i_path, has_r)。"""
    for letter in string.ascii_uppercase:
        root = f"{letter}:\\$Recycle.Bin"
        if not os.path.isdir(root):
            continue
        try:
            sids = os.listdir(root)
        except OSError:
            continue
        for sid in sids:
            sid_dir = os.path.join(root, sid)
            if not os.path.isdir(sid_dir):
                continue
            try:
                entries = os.listdir(sid_dir)
            except OSError:
                # 典型：S-1-5-18 需要 SYSTEM 权限
                print(f"  [跳过] 无权访问 {sid_dir}")
                continue
            # 建立 ID -> 是否存在 $R 的映射（大小写不敏感）
            r_ids = set()
            i_names = []
            for name in entries:
                if name.startswith("$R"):
                    r_ids.add(name[2:].upper())
                elif name.startswith("$I"):
                    i_names.append(name)
            for i_name in i_names:
                i_id = i_name[2:].upper()
                yield sid_dir, i_name, os.path.join(sid_dir, i_name), i_id in r_ids


def main() -> int:
    parser = argparse.ArgumentParser(description="清理回收站孤儿 $I 索引记录")
    parser.add_argument(
        "--execute",
        action="store_true",
        help="实际删除孤儿 $I（缺省为只读预览）",
    )
    args = parser.parse_args()

    print("=" * 66)
    print("回收站孤儿 $I 索引扫描" + ("（执行模式）" if args.execute else "（只读预览）"))
    print("=" * 66)

    total_i = 0
    orphans = []
    paired = 0

    for sid_dir, i_name, i_path, has_r in enumerate_recycle_bin():
        total_i += 1
        if has_r:
            paired += 1
        else:
            orphans.append((sid_dir, i_name, i_path))

    print()
    print(f"$I 索引总数       : {total_i}")
    print(f"配对完整（有 $R）  : {paired}")
    print(f"孤儿（无 $R）      : {len(orphans)}")
    print()

    if not orphans:
        print("未发现孤儿记录，回收站索引正常。")
        return 0

    orphan_bytes = 0
    for _, _, i_path in orphans:
        try:
            orphan_bytes += os.path.getsize(i_path)
        except OSError:
            pass
    print(f"孤儿索引占用空间   : {orphan_bytes / 1024:.1f} KB")
    print()

    print("--- 孤儿记录原路径（最多显示 30 条）---")
    for idx, (sid_dir, i_name, i_path) in enumerate(orphans[:30], 1):
        origin = read_original_path(i_path) or "（无法解析路径）"
        print(f"{idx:3d}. {origin}")
    if len(orphans) > 30:
        print(f"     ... 其余 {len(orphans) - 30} 条省略")
    print()

    if not args.execute:
        print("=" * 66)
        print("以上为只读预览，未做任何改动。")
        print("确认无误后，加 --execute 参数执行清理：")
        print(f"    python {os.path.basename(__file__)} --execute")
        print("=" * 66)
        return 0

    removed = 0
    failed = 0
    for sid_dir, i_name, i_path in orphans:
        try:
            os.remove(i_path)
            removed += 1
        except OSError as exc:
            failed += 1
            print(f"  [失败] {i_path}: {exc}")

    print("=" * 66)
    print(f"已删除孤儿索引: {removed}")
    print(f"失败          : {failed}")
    print("回收站 $R 数据文件未被触碰。请重新打开回收站验证速度。")
    print("=" * 66)
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
