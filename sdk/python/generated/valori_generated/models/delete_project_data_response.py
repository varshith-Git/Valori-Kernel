from collections.abc import Mapping
from typing import (
    TYPE_CHECKING,
    Any,
    TypeVar,
)

from attrs import define as _attrs_define
from attrs import field as _attrs_field

if TYPE_CHECKING:
    from ..models.project_data_deletion_error import ProjectDataDeletionError


T = TypeVar("T", bound="DeleteProjectDataResponse")


@_attrs_define
class DeleteProjectDataResponse:
    """
    Attributes:
        deleted_key_count (int):
        errors (list['ProjectDataDeletionError']):
        failed_key_count (int):
        fully_cleaned (bool):
    """

    deleted_key_count: int
    errors: list["ProjectDataDeletionError"]
    failed_key_count: int
    fully_cleaned: bool
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)

    def to_dict(self) -> dict[str, Any]:
        deleted_key_count = self.deleted_key_count

        errors = []
        for errors_item_data in self.errors:
            errors_item = errors_item_data.to_dict()
            errors.append(errors_item)

        failed_key_count = self.failed_key_count

        fully_cleaned = self.fully_cleaned

        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update(
            {
                "deleted_key_count": deleted_key_count,
                "errors": errors,
                "failed_key_count": failed_key_count,
                "fully_cleaned": fully_cleaned,
            }
        )

        return field_dict

    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.project_data_deletion_error import ProjectDataDeletionError

        d = dict(src_dict)
        deleted_key_count = d.pop("deleted_key_count")

        errors = []
        _errors = d.pop("errors")
        for errors_item_data in _errors:
            errors_item = ProjectDataDeletionError.from_dict(errors_item_data)

            errors.append(errors_item)

        failed_key_count = d.pop("failed_key_count")

        fully_cleaned = d.pop("fully_cleaned")

        delete_project_data_response = cls(
            deleted_key_count=deleted_key_count,
            errors=errors,
            failed_key_count=failed_key_count,
            fully_cleaned=fully_cleaned,
        )

        delete_project_data_response.additional_properties = d
        return delete_project_data_response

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
