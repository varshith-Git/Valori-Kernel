from http import HTTPStatus
from typing import Any, Optional, Union

import httpx

from ... import errors
from ...client import AuthenticatedClient, Client
from ...models.api_error import ApiError
from ...models.delete_project_data_request import DeleteProjectDataRequest
from ...models.delete_project_data_response import DeleteProjectDataResponse
from ...types import Response


def _get_kwargs(
    *,
    body: DeleteProjectDataRequest,
) -> dict[str, Any]:
    headers: dict[str, Any] = {}

    _kwargs: dict[str, Any] = {
        "method": "delete",
        "url": "/v1/storage/project-data",
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs


def _parse_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Optional[Union[ApiError, DeleteProjectDataResponse]]:
    if response.status_code == 200:
        response_200 = DeleteProjectDataResponse.from_dict(response.json())

        return response_200

    if response.status_code == 400:
        response_400 = ApiError.from_dict(response.json())

        return response_400

    if response.status_code == 401:
        response_401 = ApiError.from_dict(response.json())

        return response_401

    if response.status_code == 403:
        response_403 = ApiError.from_dict(response.json())

        return response_403

    if response.status_code == 412:
        response_412 = ApiError.from_dict(response.json())

        return response_412

    if response.status_code == 500:
        response_500 = ApiError.from_dict(response.json())

        return response_500

    if client.raise_on_unexpected_status:
        raise errors.UnexpectedStatus(response.status_code, response.content)
    else:
        return None


def _build_response(
    *, client: Union[AuthenticatedClient, Client], response: httpx.Response
) -> Response[Union[ApiError, DeleteProjectDataResponse]]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient,
    body: DeleteProjectDataRequest,
) -> Response[Union[ApiError, DeleteProjectDataResponse]]:
    """Delete this worker's project-scoped object-store data

     Idempotent: deletes every snapshot/WAL/manifest object this worker's object-store backend can reach,
    then writes a durable, generation-ordered deletion marker that fences any late write from a stale
    retry of the same (or an earlier) provisioning generation. Requires an unrestricted key
    (`authorize_project_wide`) and that `project_id` matches this worker's configured
    `VALORI_PROJECT_ID`.

    Args:
        body (DeleteProjectDataRequest):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ApiError, DeleteProjectDataResponse]]
    """

    kwargs = _get_kwargs(
        body=body,
    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)


def sync(
    *,
    client: AuthenticatedClient,
    body: DeleteProjectDataRequest,
) -> Optional[Union[ApiError, DeleteProjectDataResponse]]:
    """Delete this worker's project-scoped object-store data

     Idempotent: deletes every snapshot/WAL/manifest object this worker's object-store backend can reach,
    then writes a durable, generation-ordered deletion marker that fences any late write from a stale
    retry of the same (or an earlier) provisioning generation. Requires an unrestricted key
    (`authorize_project_wide`) and that `project_id` matches this worker's configured
    `VALORI_PROJECT_ID`.

    Args:
        body (DeleteProjectDataRequest):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ApiError, DeleteProjectDataResponse]
    """

    return sync_detailed(
        client=client,
        body=body,
    ).parsed


async def asyncio_detailed(
    *,
    client: AuthenticatedClient,
    body: DeleteProjectDataRequest,
) -> Response[Union[ApiError, DeleteProjectDataResponse]]:
    """Delete this worker's project-scoped object-store data

     Idempotent: deletes every snapshot/WAL/manifest object this worker's object-store backend can reach,
    then writes a durable, generation-ordered deletion marker that fences any late write from a stale
    retry of the same (or an earlier) provisioning generation. Requires an unrestricted key
    (`authorize_project_wide`) and that `project_id` matches this worker's configured
    `VALORI_PROJECT_ID`.

    Args:
        body (DeleteProjectDataRequest):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[Union[ApiError, DeleteProjectDataResponse]]
    """

    kwargs = _get_kwargs(
        body=body,
    )

    response = await client.get_async_httpx_client().request(**kwargs)

    return _build_response(client=client, response=response)


async def asyncio(
    *,
    client: AuthenticatedClient,
    body: DeleteProjectDataRequest,
) -> Optional[Union[ApiError, DeleteProjectDataResponse]]:
    """Delete this worker's project-scoped object-store data

     Idempotent: deletes every snapshot/WAL/manifest object this worker's object-store backend can reach,
    then writes a durable, generation-ordered deletion marker that fences any late write from a stale
    retry of the same (or an earlier) provisioning generation. Requires an unrestricted key
    (`authorize_project_wide`) and that `project_id` matches this worker's configured
    `VALORI_PROJECT_ID`.

    Args:
        body (DeleteProjectDataRequest):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Union[ApiError, DeleteProjectDataResponse]
    """

    return (
        await asyncio_detailed(
            client=client,
            body=body,
        )
    ).parsed
