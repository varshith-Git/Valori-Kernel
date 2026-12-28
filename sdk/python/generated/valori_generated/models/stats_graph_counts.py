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

T = TypeVar("T", bound="StatsGraphCounts")


@_attrs_define
class StatsGraphCounts:
    """
    Attributes:
        nodes (int):
        edges (Union[None, Unset, int]): `null` when not available without an expensive, disproportionate
            computation for this scope — see the field's use site for which
            scope and why (collection-scoped edge counts specifically; node-wide
            edge counts ARE available, at the same cost `/health` already pays).
    """

    nodes: int
    edges: Union[None, Unset, int] = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        nodes = self.nodes

        edges: Union[None, Unset, int]
        if isinstance(self.edges, Unset):
            edges = UNSET
        else:
            edges = self.edges

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "nodes": nodes,
            }
        )
        if edges is not UNSET:
            field_dict["edges"] = edges

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        nodes = d.pop("nodes")

        def _parse_edges(data: object) -> Union[None, Unset, int]:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(Union[None, Unset, int], data)

        edges = _parse_edges(d.pop("edges", UNSET))

        stats_graph_counts = cls(
            nodes=nodes,
            edges=edges,
        )

        stats_graph_counts.additional_properties = d
        return stats_graph_counts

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
