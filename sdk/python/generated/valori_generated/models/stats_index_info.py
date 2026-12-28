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

T = TypeVar("T", bound="StatsIndexInfo")


@_attrs_define
class StatsIndexInfo:
    """
    Attributes:
        ready (bool): True once a generation is actively serving searches.
        index_type (Union[None, Unset, str]): `null` when no index is configured (brute-force/exact search).
    """

    ready: bool
    index_type: Union[None, Unset, str] = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        ready = self.ready

        index_type: Union[None, Unset, str]
        if isinstance(self.index_type, Unset):
            index_type = UNSET
        else:
            index_type = self.index_type

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "ready": ready,
            }
        )
        if index_type is not UNSET:
            field_dict["index_type"] = index_type

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        ready = d.pop("ready")

        def _parse_index_type(data: object) -> Union[None, Unset, str]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, str], data)

        index_type = _parse_index_type(d.pop("index_type", UNSET))

        stats_index_info = cls(
            ready=ready,
            index_type=index_type,
        )

        stats_index_info.additional_properties = d
        return stats_index_info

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
