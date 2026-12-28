from collections.abc import Mapping
from typing import (
    Any,
    TypeVar,
    Union,
    cast,
)

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

T = TypeVar("T", bound="StatsStorageInfo")


@_attrs_define
class StatsStorageInfo:
    """Phase 3 WP3.5 — storage accounting. Deliberately narrow: these are the
    only two fields in WP3.5's candidate list ("logical vector payload
    bytes", "metadata payload bytes") this data model can compute EXACTLY,
    in O(this collection's own record count) — summed in the same pass
    `records`/`graph.nodes` already walk, not a second traversal. Everything
    else in that list (graph storage, index storage, per-namespace physical
    database/WAL/snapshot storage) genuinely requires either a whole-database
    scan this phase's brief forbids, or a storage-layer redesign this phase's
    brief explicitly defers — see docs/OBSERVABILITY.md's statistics section.
    `physical_storage_bytes` is always `null`: WAL/snapshot artifacts are
    shared across every collection in the project, so there is no exact
    per-collection physical byte count to report, and this phase does not
    estimate one by proportional multiplication (explicitly forbidden —
    inaccurate across differing dimensions/metadata sizes/indexes/graph
    structure).

        Attributes:
            logical_vector_bytes (int): Exact: sum of `vector.len() * 4` (Q16.16 = 4 bytes/dimension) across
                every live record in this collection.
            metadata_bytes (int): Exact: sum of each live record's stored metadata length, in bytes.
            physical_storage_bytes (Union[None, Unset, int]): Always `null` today — see this struct's own doc comment.
    """

    logical_vector_bytes: int
    metadata_bytes: int
    physical_storage_bytes: Union[None, Unset, int] = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        logical_vector_bytes = self.logical_vector_bytes

        metadata_bytes = self.metadata_bytes

        physical_storage_bytes: Union[None, Unset, int]
        if isinstance(self.physical_storage_bytes, Unset):
            physical_storage_bytes = UNSET
        else:
            physical_storage_bytes = self.physical_storage_bytes

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "logical_vector_bytes": logical_vector_bytes,
                "metadata_bytes": metadata_bytes,
            }
        )
        if physical_storage_bytes is not UNSET:
            field_dict["physical_storage_bytes"] = physical_storage_bytes

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        logical_vector_bytes = d.pop("logical_vector_bytes")

        metadata_bytes = d.pop("metadata_bytes")

        def _parse_physical_storage_bytes(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        physical_storage_bytes = _parse_physical_storage_bytes(
            d.pop("physical_storage_bytes", UNSET)
        )

        stats_storage_info = cls(
            logical_vector_bytes=logical_vector_bytes,
            metadata_bytes=metadata_bytes,
            physical_storage_bytes=physical_storage_bytes,
        )

        stats_storage_info.additional_properties = d
        return stats_storage_info

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
